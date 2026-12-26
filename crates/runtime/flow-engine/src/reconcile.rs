#![deny(warnings)]
//! 节点挂起恢复对账：处理 `Paused` / `WaitingInput` / `WaitingApproval` 节点的人工输入、引导与回跳。

use std::collections::BTreeMap;

use flow_domain::{MANAGER_NODE_ID, redact_json_value, validate_and_normalize_inputs};
use flow_protocol::{
    EdgeSpec, InputFieldSpec, NodeKind, NodeRunStatus, PendingJumpSpec, RunStatus, TokenUsage,
    WorkflowIr,
};
use flow_storage::{ApprovalRow, RunRow};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::report_cache::{BuildReportParams, RunReportCache, build_node_report};
use crate::resume::finalize_resumed_pass;
use crate::rework::{
    JumpRequestOptions, JumpTriggerSource, consume_pending_jump, trigger_jump_back,
};
use crate::state::{RunRuntimeState, persist_node_run_full};
use crate::{EngineError, EngineOutcome, WorkflowEngine};

/// 在调度循环收到取消信号时区分终态取消、异步回跳、立即暂停与租约让出。
#[allow(clippy::too_many_arguments)]
pub async fn handle_cancelled_or_yield(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    cancel: &CancellationToken,
    suspend_status: &mut Option<RunStatus>,
) -> Result<Option<EngineOutcome>, EngineError> {
    if !cancel.is_cancelled() {
        return Ok(None);
    }
    let db_run = engine.storage().runs().get_by_id(run.id).await?;
    if let Some(r) = db_run.as_ref() {
        if r.cancel_requested {
            *suspend_status = Some(RunStatus::Cancelled);
            return Ok(None);
        }
        if let Some(raw_pj) = &r.pending_jump
            && let Ok(pj) = serde_json::from_value::<PendingJumpSpec>(raw_pj.clone())
        {
            consume_pending_jump(engine.storage(), run.id, ir, edges, state, pj).await?;
            let vars_json = redact_json_value(&json!(state.variables));
            let usage_json = json!(state.usage_totals);
            engine
                .storage()
                .runs()
                .finish_or_suspend_lease(
                    run.id,
                    &engine.config().worker_id,
                    run.execution_generation,
                    RunStatus::Queued,
                    &vars_json,
                    &usage_json,
                    None,
                )
                .await?;
            let _ = engine.storage().event_bus().notify_run_queued().await;
            return Ok(Some(EngineOutcome {
                status: RunStatus::Queued,
                usage: state.usage_totals.clone(),
                error: None,
            }));
        }
        if r.pause_requested {
            *suspend_status = Some(RunStatus::Paused);
            return Ok(None);
        }
    }
    Ok(Some(EngineOutcome {
        status: RunStatus::Running,
        usage: state.usage_totals.clone(),
        error: Some("租约已失效或 Worker 正在关闭，安全让出执行权".to_string()),
    }))
}

type ExtractedInputs = (BTreeMap<String, Value>, BTreeMap<String, Value>);

fn extract_validated_inputs(app: &ApprovalRow) -> Result<ExtractedInputs, EngineError> {
    let schema: Vec<InputFieldSpec> =
        serde_json::from_value(app.input_schema.clone()).unwrap_or_default();
    let raw_map: BTreeMap<String, Value> = app
        .input_values
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    if schema.is_empty() && raw_map.is_empty() {
        return Ok((BTreeMap::new(), BTreeMap::new()));
    }
    let validated = validate_and_normalize_inputs(&schema, &raw_map)
        .map_err(|e| EngineError::Domain(format!("节点 `{}` 输入校验失败: {e}", app.node_id)))?;
    Ok((validated.values, validated.promoted))
}

/// 在 Run 启动/恢复前对账所有 `Paused` / `WaitingInput` / `WaitingApproval` 节点并应用人工裁决。
pub async fn reconcile_waiting_interactions(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    approvals: &[ApprovalRow],
    state: &mut RunRuntimeState,
    mut report_cache: Option<&mut RunReportCache>,
) -> Result<Option<String>, EngineError> {
    state.variables.remove("_manager_pending_human");
    let already_reconciled_mgr_id = state
        .variables
        .get("_manager_reconciled_approval_id")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    if let Some(mgr_app) = approvals
        .iter()
        .filter(|a| a.node_id == MANAGER_NODE_ID)
        .max_by_key(|a| (a.created_at, a.lock_version))
    {
        let mgr_app_id = mgr_app.id.to_string();
        match mgr_app.status.as_str() {
            "pending" => {
                let st = if mgr_app.interaction_kind == "input" {
                    "waiting_input"
                } else {
                    "waiting_approval"
                };
                state
                    .variables
                    .insert("_manager_pending_human".to_string(), json!(st));
            }
            "approved" | "submitted" | "continued" | "ignored"
                if already_reconciled_mgr_id.as_deref() != Some(mgr_app_id.as_str()) =>
            {
                state.variables.insert(
                    "_manager_reconciled_approval_id".to_string(),
                    json!(mgr_app_id),
                );
                state.manager_completion_done = true;
                state.variables.insert(
                    "_manager_completion_approved".to_string(),
                    json!(mgr_app.status != "ignored"),
                );
            }
            "rejected" | "jumped"
                if already_reconciled_mgr_id.as_deref() != Some(mgr_app_id.as_str()) =>
            {
                // 仅消费一次该审批 ID，避免后续暂停/恢复再次重放同一条历史驳回引发死循环。
                state.variables.insert(
                    "_manager_reconciled_approval_id".to_string(),
                    json!(mgr_app_id),
                );
                let reason = mgr_app
                    .feedback
                    .clone()
                    .unwrap_or_else(|| "人工驳回管理 Agent 终态验收".to_string());
                if let Some(target) = mgr_app
                    .reject_to
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    state.manager_completion_done = false;
                    state.variables.remove("_manager_completion_approved");
                    trigger_jump_back(
                        engine.storage(),
                        run.id,
                        ir,
                        edges,
                        state,
                        target,
                        target,
                        &reason,
                        json!([]),
                        JumpRequestOptions {
                            source: Some(JumpTriggerSource::Human),
                            feedback: Some(reason.clone()),
                            actor_user_id: mgr_app.decided_by,
                            ..Default::default()
                        },
                    )
                    .await?;
                } else {
                    return Ok(Some(reason));
                }
            }
            _ => {}
        }
    }

    for node in &ir.nodes {
        let cur_status = state.nodes.get(&node.id).map(|t| t.status);
        let is_waiting = matches!(
            cur_status,
            Some(
                NodeRunStatus::Paused
                    | NodeRunStatus::WaitingInput
                    | NodeRunStatus::WaitingApproval
            )
        );
        if !is_waiting {
            continue;
        }

        if matches!(&node.kind, NodeKind::SubFlow { .. })
            && let Some(child_id) = state
                .nodes
                .get(&node.id)
                .and_then(|t| t.outputs.get("child_run_id"))
                .and_then(|v| v.as_str())
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
            && let Some(child_run) = engine.storage().runs().get_by_id(child_id).await?
        {
            if child_run.status == "succeeded" {
                let extra_out = BTreeMap::from([
                    ("child_run_id".to_string(), json!(child_run.id)),
                    ("child_status".to_string(), json!(child_run.status)),
                    (
                        "child_variables".to_string(),
                        redact_json_value(&child_run.variables),
                    ),
                ]);
                finalize_resumed_pass(
                    engine,
                    run.id,
                    &node.id,
                    edges,
                    state,
                    None,
                    "子工作流通过",
                    extra_out,
                    BTreeMap::new(),
                )
                .await?;
                continue;
            } else if matches!(child_run.status.as_str(), "failed" | "cancelled") {
                let detail = child_run
                    .error
                    .as_deref()
                    .map(|e| format!(": {e}"))
                    .unwrap_or_default();
                return Ok(Some(format!(
                    "子工作流 `{child_id}` 已终止（{}）{detail}",
                    child_run.status
                )));
            }
        }

        let Some(app) = approvals
            .iter()
            .filter(|a| a.node_id == node.id)
            .max_by_key(|a| (a.created_at, a.lock_version))
        else {
            if cur_status == Some(NodeRunStatus::Paused)
                && !run.pause_requested
                && let Some(t) = state.nodes.get_mut(&node.id)
            {
                t.status = NodeRunStatus::Pending;
                t.interaction_phase = None;
                t.attempt_reserved = false;
            }
            continue;
        };

        if app.status == "pending" {
            continue;
        }

        let node_reject_to = match &node.kind {
            NodeKind::Approval { reject_to, .. } => reject_to.clone(),
            _ => node.policy.reject_to.clone(),
        };
        let (norm_inputs, promoted_inputs) = extract_validated_inputs(app)?;

        if !norm_inputs.is_empty() {
            let slot = state
                .variables
                .entry("_node_inputs".to_string())
                .or_insert_with(|| json!({}));
            if let Value::Object(map) = slot {
                map.insert(node.id.clone(), redact_json_value(&json!(norm_inputs)));
            }
        }
        for (k, v) in &promoted_inputs {
            state.variables.insert(k.clone(), redact_json_value(v));
        }

        match (app.interaction_phase.as_str(), app.status.as_str()) {
            ("before", "approved" | "submitted" | "continued") => {
                if let Some(fb) = app
                    .feedback
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let slot = state
                        .variables
                        .entry("_guidance".to_string())
                        .or_insert_with(|| json!({}));
                    if let Value::Object(map) = slot {
                        map.insert(node.id.clone(), json!(fb));
                    }
                }
                let tracker = state.nodes.entry(node.id.clone()).or_default();
                tracker.before_satisfied = true;
                tracker.status = NodeRunStatus::Pending;
                tracker.interaction_phase = Some("before".to_string());
                tracker.attempt_reserved = true;
                persist_node_run_full(
                    engine.storage(),
                    run.id,
                    &node.id,
                    tracker.attempt.max(1),
                    tracker.rework_count,
                    NodeRunStatus::Pending,
                    false,
                    Some("before"),
                    tracker.git_head_sha.as_deref(),
                    &BTreeMap::new(),
                    None,
                    None,
                    &TokenUsage::default(),
                    None,
                    None,
                    None,
                )
                .await?;
            }
            ("during" | "after", "approved" | "submitted" | "continued") => {
                let mut extra_out = BTreeMap::new();
                if !norm_inputs.is_empty() {
                    extra_out.insert(
                        "human_input".to_string(),
                        redact_json_value(&json!(norm_inputs)),
                    );
                }
                finalize_resumed_pass(
                    engine,
                    run.id,
                    &node.id,
                    edges,
                    state,
                    app.feedback.as_deref(),
                    "人工确认通过",
                    extra_out,
                    promoted_inputs,
                )
                .await?;
                if let Some(cache) = report_cache.as_deref_mut()
                    && let Some(t) = state.nodes.get(&node.id)
                {
                    let entry = build_node_report(
                        engine.storage(),
                        run.id,
                        BuildReportParams {
                            node,
                            attempt: t.attempt.max(1),
                            rework_count: t.rework_count,
                            node_status: NodeRunStatus::Succeeded,
                            handled_by: Some("human_resumed"),
                            started_at: t.started_at,
                            outputs: &t.outputs,
                            error: None,
                            fallback_summary: "人工确认通过",
                        },
                    )
                    .await;
                    cache.append_entry(engine.storage(), entry).await;
                }
            }
            (_, "guided") => {
                let fb = app.feedback.clone().unwrap_or_default();
                let slot = state
                    .variables
                    .entry("_guidance".to_string())
                    .or_insert_with(|| json!({}));
                if let Value::Object(map) = slot {
                    map.insert(node.id.clone(), json!(fb));
                }
                state
                    .variables
                    .insert("human_guidance".to_string(), json!(fb));

                if matches!(&node.kind, NodeKind::Approval { .. }) {
                    if let Some(target) = app.reject_to.clone().or(node_reject_to) {
                        trigger_jump_back(
                            engine.storage(),
                            run.id,
                            ir,
                            edges,
                            state,
                            &node.id,
                            &target,
                            &fb.clone(),
                            json!([]),
                            JumpRequestOptions {
                                source: Some(JumpTriggerSource::Human),
                                feedback: Some(fb),
                                inputs: norm_inputs,
                                actor_user_id: app.decided_by,
                                ..Default::default()
                            },
                        )
                        .await?;
                    } else {
                        finalize_resumed_pass(
                            engine,
                            run.id,
                            &node.id,
                            edges,
                            state,
                            app.feedback.as_deref(),
                            "审批附带引导放行",
                            BTreeMap::new(),
                            promoted_inputs,
                        )
                        .await?;
                    }
                } else if app.interaction_phase != "before" {
                    let skip_slot = state
                        .variables
                        .entry("_skip_before_once".to_string())
                        .or_insert_with(|| json!({}));
                    if let Value::Object(m) = skip_slot {
                        m.insert(node.id.clone(), json!(true));
                    }
                    engine
                        .storage()
                        .runs()
                        .mark_nodes_reworked(run.id, std::slice::from_ref(&node.id))
                        .await?;
                    if let Some(t) = state.nodes.get_mut(&node.id) {
                        t.status = NodeRunStatus::Pending;
                        t.attempt_reserved = false;
                        t.interaction_phase = None;
                        t.usage = TokenUsage::default();
                    }
                } else if let Some(t) = state.nodes.get_mut(&node.id) {
                    t.before_satisfied = true;
                    t.status = NodeRunStatus::Pending;
                }
            }
            (_, "ignored") => {
                let reason = app
                    .feedback
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("人工忽略跳过");
                crate::resume::mark_skipped_node(engine, run, edges, state, node, reason).await?;
            }
            (_, "rejected" | "jumped") => {
                let reason = app
                    .feedback
                    .clone()
                    .unwrap_or_else(|| "人工发起跳回前置节点".to_string());
                if let Some(target) = app.reject_to.clone().or(node_reject_to) {
                    trigger_jump_back(
                        engine.storage(),
                        run.id,
                        ir,
                        edges,
                        state,
                        &node.id,
                        &target,
                        &reason,
                        json!([]),
                        JumpRequestOptions {
                            source: Some(JumpTriggerSource::Human),
                            feedback: Some(reason.clone()),
                            inputs: norm_inputs,
                            actor_user_id: app.decided_by,
                            ..Default::default()
                        },
                    )
                    .await?;
                } else {
                    if let Some(t) = state.nodes.get_mut(&node.id) {
                        t.status = NodeRunStatus::Failed;
                        t.error = Some(reason.clone());
                    }
                    return Ok(Some(reason));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}
