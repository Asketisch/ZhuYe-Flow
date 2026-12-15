#![deny(warnings)]
//! 全节点运行前与运行后交互检查（断点暂停与结构化等待输入）。

use std::collections::BTreeMap;

use flow_domain::{redact_json_value, render_str_strict};
use flow_protocol::{
    FlowEventCategory, GateResult, InteractionKind, InteractionPhase, NodeInputSpec, NodeKind,
    NodeRunStatus, NodeSpec, TokenUsage, WorkflowIr,
};
use flow_storage::RunRow;
use serde_json::{Value, json};

use crate::state::{RunRuntimeState, emit_flow_event, persist_node_run_full};
use crate::{EngineError, WorkflowEngine};

struct ResolvedInteractionPrompt {
    kind: InteractionKind,
    status: NodeRunStatus,
    prompt: String,
    schema: Value,
    assignees: Value,
}

fn build_interaction_prompt(
    node: &NodeSpec,
    input_spec: Option<&NodeInputSpec>,
    phase: InteractionPhase,
    vars: &BTreeMap<String, Value>,
) -> Result<ResolvedInteractionPrompt, EngineError> {
    let (kind, status, raw_prompt, schema, assignees) = if let Some(spec) = input_spec {
        let fallback = match phase {
            InteractionPhase::Before => format!("节点「{}」等待填写执行前输入参数", node.title),
            _ => format!("节点「{}」已执行完毕，请补充确认信息后放行下游", node.title),
        };
        let p = if spec.prompt.trim().is_empty() {
            fallback
        } else {
            spec.prompt.clone()
        };
        (
            InteractionKind::Input,
            NodeRunStatus::WaitingInput,
            p,
            json!(spec.fields),
            json!({
                "roles": spec.assignee_roles,
                "users": spec.assignee_users,
            }),
        )
    } else {
        let p = match phase {
            InteractionPhase::Before => {
                format!("节点「{}」已暂停在执行前断点，请确认后继续", node.title)
            }
            _ => format!(
                "节点「{}」已暂停在执行后断点，请检查产出并决定放行或跳回前置节点",
                node.title
            ),
        };
        (
            InteractionKind::Breakpoint,
            NodeRunStatus::Paused,
            p,
            json!([]),
            json!({ "roles": [], "users": [] }),
        )
    };

    let prompt = render_str_strict(&raw_prompt, vars).map_err(|e| {
        EngineError::Domain(format!(
            "节点 {} ({}) 交互提示词渲染失败: {e}",
            node.id,
            phase.as_str()
        ))
    })?;

    Ok(ResolvedInteractionPrompt {
        kind,
        status,
        prompt,
        schema,
        assignees,
    })
}

fn node_default_reject_to(node: &NodeSpec) -> Option<&str> {
    match &node.kind {
        NodeKind::Approval { reject_to, .. } => reject_to.as_deref(),
        _ => node.policy.reject_to.as_deref(),
    }
}

/// 在节点启动执行器前检查是否命中声明式断点、动态断点或 `before_input` 等待输入。
pub async fn check_before_interaction(
    engine: &WorkflowEngine,
    run: &RunRow,
    _ir: &WorkflowIr,
    node: &NodeSpec,
    state: &mut RunRuntimeState,
) -> Result<bool, EngineError> {
    let skip_once = state
        .variables
        .get_mut("_skip_before_once")
        .and_then(|v| v.as_object_mut())
        .and_then(|m| m.remove(&node.id))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if skip_once {
        if let Some(t) = state.nodes.get_mut(&node.id) {
            t.before_satisfied = true;
        }
        return Ok(false);
    }

    if state
        .nodes
        .get(&node.id)
        .is_some_and(|t| t.before_satisfied)
    {
        return Ok(false);
    }

    let before_input = node.interaction.before_input.as_ref();
    let hit_bp = node.interaction.pause_before
        || state
            .runtime_breakpoints
            .before
            .iter()
            .any(|id| id == &node.id);

    if before_input.is_none() && !hit_bp {
        return Ok(false);
    }

    let resolved = build_interaction_prompt(
        node,
        before_input,
        InteractionPhase::Before,
        &state.variables,
    )?;

    let tracker = state.nodes.entry(node.id.clone()).or_default();
    if !tracker.attempt_reserved {
        tracker.attempt += 1;
        tracker.attempt_reserved = true;
    }
    let attempt = tracker.attempt;
    let rework_count = tracker.rework_count;
    tracker.status = resolved.status;
    tracker.interaction_phase = Some("before".to_string());

    persist_node_run_full(
        engine.storage(),
        run.id,
        &node.id,
        attempt,
        rework_count,
        resolved.status,
        false,
        Some("before"),
        None,
        &BTreeMap::new(),
        None,
        None,
        &TokenUsage::default(),
        None,
        None,
        None,
    )
    .await?;

    let row = engine
        .storage()
        .approvals()
        .create_interaction(
            run.id,
            run.project_id,
            &node.id,
            resolved.kind,
            InteractionPhase::Before,
            &resolved.prompt,
            resolved.assignees,
            resolved.schema.clone(),
            node_default_reject_to(node),
            attempt,
        )
        .await?;

    let event_type = if resolved.status == NodeRunStatus::WaitingInput {
        "node.waiting_input"
    } else {
        "node.paused"
    };
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(&node.id),
        FlowEventCategory::Control,
        event_type,
        json!({
            "interaction_id": row.id,
            "kind": resolved.kind.as_str(),
            "phase": "before",
            "prompt": resolved.prompt,
            "input_schema": resolved.schema,
        }),
    )
    .await;

    Ok(true)
}

/// 在节点执行完成后、激活下游边之前检查是否命中执行后断点或 `after_input`。
#[allow(clippy::too_many_arguments)]
pub async fn apply_after_interaction_if_needed(
    engine: &WorkflowEngine,
    run: &RunRow,
    node: &NodeSpec,
    state: &mut RunRuntimeState,
    attempt: i32,
    outputs: BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    gate_result: Option<GateResult>,
    usage: TokenUsage,
    git_head_sha: Option<String>,
) -> Result<bool, EngineError> {
    let after_input = node.interaction.after_input.as_ref();
    let hit_bp = node.interaction.pause_after
        || state
            .runtime_breakpoints
            .after
            .iter()
            .any(|id| id == &node.id);

    if after_input.is_none() && !hit_bp {
        return Ok(false);
    }

    if !promoted.is_empty() {
        let slot = state
            .variables
            .entry("_pending_promoted".to_string())
            .or_insert_with(|| json!({}));
        if let Value::Object(map) = slot {
            map.insert(node.id.clone(), redact_json_value(&json!(promoted)));
        }
    }

    let mut prompt_vars = state.variables.clone();
    prompt_vars.insert("outputs".to_string(), redact_json_value(&json!(outputs)));
    let resolved =
        build_interaction_prompt(node, after_input, InteractionPhase::After, &prompt_vars)?;

    let tracker = state.nodes.entry(node.id.clone()).or_default();
    tracker.status = resolved.status;
    tracker.interaction_phase = Some("after".to_string());
    tracker.outputs = outputs;
    tracker.gate_result = gate_result;
    tracker.usage.add_assign(&usage);
    if git_head_sha.is_some() {
        tracker.git_head_sha = git_head_sha;
    }

    persist_node_run_full(
        engine.storage(),
        run.id,
        &node.id,
        attempt,
        tracker.rework_count,
        resolved.status,
        false,
        Some("after"),
        tracker.git_head_sha.as_deref(),
        &tracker.outputs,
        tracker.gate_result.as_ref(),
        None,
        &tracker.usage,
        None,
        None,
        None,
    )
    .await?;

    let row = engine
        .storage()
        .approvals()
        .create_interaction(
            run.id,
            run.project_id,
            &node.id,
            resolved.kind,
            InteractionPhase::After,
            &resolved.prompt,
            resolved.assignees,
            resolved.schema.clone(),
            node_default_reject_to(node),
            attempt,
        )
        .await?;

    let event_type = if resolved.status == NodeRunStatus::WaitingInput {
        "node.waiting_input"
    } else {
        "node.paused"
    };
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(&node.id),
        FlowEventCategory::Control,
        event_type,
        json!({
            "interaction_id": row.id,
            "kind": resolved.kind.as_str(),
            "phase": "after",
            "prompt": resolved.prompt,
            "input_schema": resolved.schema,
        }),
    )
    .await;

    Ok(true)
}
