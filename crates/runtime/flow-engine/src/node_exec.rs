#![deny(warnings)]
//! 单节点执行器驱动：严格模板渲染、重试、审批触发与执行器分派。

use std::collections::BTreeMap;
use std::path::Path;

use flow_domain::{redact_json_value, render_str_strict, resolve_node_scope};
use flow_nodes::{ActiveSandbox, NodeError, NodeOutput, NodeRunContext};
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateDecision, GateResult, InputFieldSpec, InteractionKind,
    InteractionPhase, NodeKind, NodeRunStatus, NodeSpec, TokenUsage, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::git_prep::read_workspace_git_head;
use crate::state::{build_node_exec_vars, build_prompt_with_feedback, emit_flow_event};
use crate::subflow::{collect_node_artifacts, execute_subflow_node};
use crate::{EngineError, WorkflowEngine};

/// 单节点调度执行结果。
pub struct SingleNodeOutcome {
    pub status: NodeRunStatus,
    pub outputs: BTreeMap<String, Value>,
    pub promoted: BTreeMap<String, Value>,
    pub gate_result: Option<GateResult>,
    pub usage: TokenUsage,
    pub error: Option<String>,
    pub artifacts_json: BTreeMap<String, Value>,
    pub git_head_sha: Option<String>,
}

#[allow(clippy::too_many_arguments)]
async fn create_pending_interaction_outcome(
    engine: &WorkflowEngine,
    run: &RunRow,
    node_id: &str,
    kind: InteractionKind,
    prompt: &str,
    assignees: Value,
    input_schema: &[InputFieldSpec],
    reject_to: Option<&str>,
    outputs: BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    gate_result: Option<GateResult>,
    usage: TokenUsage,
    artifacts_json: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
    attempt: i32,
) -> Result<SingleNodeOutcome, EngineError> {
    let schema_json = json!(input_schema);
    let approval = engine
        .storage()
        .approvals()
        .create_interaction(
            run.id,
            run.project_id,
            node_id,
            kind,
            InteractionPhase::During,
            prompt,
            assignees,
            schema_json.clone(),
            reject_to,
            attempt,
        )
        .await?;

    let event_type = if kind == InteractionKind::Input {
        "node.waiting_input"
    } else {
        "approval.requested"
    };
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(node_id),
        FlowEventCategory::Control,
        event_type,
        json!({
            "approval_id": approval.id,
            "interaction_id": approval.id,
            "kind": kind.as_str(),
            "phase": "during",
            "prompt": prompt,
            "reject_to": reject_to,
            "input_schema": schema_json,
        }),
    )
    .await;

    let mut out_map = outputs;
    out_map.insert("approval_id".to_string(), json!(approval.id));

    let status = if kind == InteractionKind::Input {
        NodeRunStatus::WaitingInput
    } else {
        NodeRunStatus::WaitingApproval
    };

    Ok(SingleNodeOutcome {
        status,
        outputs: out_map,
        promoted,
        gate_result,
        usage,
        error: None,
        artifacts_json,
        git_head_sha,
    })
}

/// 执行单个工作流节点（含严格模板校验、自动重试、审批/等待输入创建、子工作流嵌套与产物持久化）。
#[allow(clippy::too_many_arguments)]
pub async fn run_node_attempt(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
    attempt: i32,
    global_vars: &BTreeMap<String, Value>,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
    depth: u8,
) -> Result<SingleNodeOutcome, EngineError> {
    let git_head_sha = read_workspace_git_head(workspace_dir).await;
    let exec_vars = build_node_exec_vars(&node.id, global_vars);
    let scope = resolve_node_scope(&exec_vars, &node.config, &node.inject_variables)
        .map_err(|e| EngineError::Domain(format!("节点 {} 模板解析错误: {e}", node.id)))?;

    let rendered_config_val = json!(scope.node_config);
    let mut prompt_vars = scope.prompt_scope.clone();
    prompt_vars.insert("config".to_string(), rendered_config_val.clone());

    match &node.kind {
        NodeKind::Approval {
            prompt,
            assignee_roles,
            assignee_users,
            reject_to,
        } => {
            let rendered_prompt = render_str_strict(prompt, &prompt_vars).map_err(|e| {
                EngineError::Domain(format!("审批节点 {} 提示词渲染错误: {e}", node.id))
            })?;
            return create_pending_interaction_outcome(
                engine,
                run,
                &node.id,
                InteractionKind::Approval,
                &rendered_prompt,
                json!({ "roles": assignee_roles, "users": assignee_users }),
                &[],
                reject_to.as_deref(),
                BTreeMap::new(),
                scope.promoted_variables,
                None,
                TokenUsage::default(),
                BTreeMap::new(),
                git_head_sha,
                attempt,
            )
            .await;
        }
        NodeKind::SubFlow {
            workflow_ref,
            version_pin,
            input_mapping,
        } => {
            return execute_subflow_node(
                engine,
                run,
                node,
                workflow_ref,
                *version_pin,
                input_mapping,
                &prompt_vars,
                scope.promoted_variables,
                cancel,
                depth,
            )
            .await;
        }
        NodeKind::Task { executor } if executor == "toolhub_publish" => {
            return crate::toolhub_publish::execute_toolhub_publish_node(
                engine,
                run,
                node,
                &rendered_config_val,
                &prompt_vars,
                scope.promoted_variables,
                workspace_dir,
                git_head_sha,
            )
            .await;
        }
        NodeKind::Task { executor } if executor == "toolhub_bind" => {
            return crate::toolhub_publish::execute_toolhub_bind_node(
                engine,
                run,
                &rendered_config_val,
                &prompt_vars,
                scope.promoted_variables,
                git_head_sha,
            )
            .await;
        }
        _ => {}
    }

    let exec_kind = match &node.kind {
        NodeKind::Task { executor } => executor.as_str(),
        NodeKind::Agent { .. } => "agent",
        NodeKind::Join => "join",
        NodeKind::Approval { .. } | NodeKind::SubFlow { .. } => unreachable!(),
    };
    let executor = engine
        .config()
        .nodes
        .get(exec_kind)
        .map_err(|e| EngineError::Execution(e.to_string()))?;

    let mut effective_config = rendered_config_val;
    if let NodeKind::Agent { node_prompt, .. } = &node.kind {
        // 先单次严格渲染 `node_prompt`（`config.prompt` 已由 `resolve_node_scope` 渲染），再拼接人工反馈/引导防 SSTI。
        let base_prompt = if let Some(p) = effective_config.get("prompt").and_then(|v| v.as_str()) {
            p.to_string()
        } else if let Some(raw_np) = node_prompt.as_deref() {
            render_str_strict(raw_np, &prompt_vars).map_err(|e| {
                EngineError::Domain(format!("Agent 节点 {} 提示词渲染错误: {e}", node.id))
            })?
        } else {
            node.title.clone()
        };
        let mut augmented = build_prompt_with_feedback(&node.id, &base_prompt, &prompt_vars);
        crate::toolhub_publish::append_knowledge_connectors_prompt(
            engine.storage(),
            run.project_id,
            run.triggered_by,
            &mut augmented,
        )
        .await;
        crate::phase_watchdog::drain_pending_steers_into_prompt(
            engine.storage(),
            run.id,
            &node.id,
            &mut augmented,
        )
        .await;
        if let Value::Object(map) = &mut effective_config {
            map.insert("prompt".to_string(), json!(augmented));
        }
    }

    let (effective_sandbox, effective_env) = match &node.sandbox {
        Some(patch) => sandbox.apply_override(patch, decrypted_env),
        None => (sandbox.clone(), decrypted_env.clone()),
    };

    let max_attempts = node.policy.max_retries.saturating_add(1);
    let mut last_err = None;
    let mut total_usage = TokenUsage::default();
    let mut node_out: Option<NodeOutput> = None;

    for retry_idx in 0..max_attempts {
        if cancel.is_cancelled() {
            return Ok(SingleNodeOutcome {
                status: NodeRunStatus::Cancelled,
                outputs: BTreeMap::new(),
                promoted: BTreeMap::new(),
                gate_result: None,
                usage: total_usage,
                error: Some("节点执行被取消".to_string()),
                artifacts_json: BTreeMap::new(),
                git_head_sha,
            });
        }

        let (tx, rx) = mpsc::channel::<FlowEvent>(256);
        let fwd_handle = crate::phase_watchdog::spawn_batched_event_forwarder(
            engine.storage().clone(),
            run.id,
            node.id.clone(),
            attempt,
            effective_sandbox.sandbox_id,
            effective_sandbox.container_name.clone(),
            rx,
        );

        let scratch_dir = workspace_dir
            .join(".zhuye_flow_scratch")
            .join(format!("{}_a{attempt}_r{retry_idx}", node.id));
        let ctx = NodeRunContext {
            run_id: run.id,
            attempt,
            rendered_config: effective_config.clone(),
            workflow_vars: prompt_vars.clone(),
            env: effective_env.clone(),
            snapshot: snapshot.clone(),
            workspace_dir: workspace_dir.to_path_buf(),
            scratch_dir,
            artifact_root_dir: engine
                .storage()
                .blob_store()
                .local_root_dir()
                .map(Path::to_path_buf),
            sandbox: effective_sandbox.clone(),
            harnesses: engine.config().harnesses.clone(),
            event_tx: tx,
            cancel: cancel.clone(),
        };

        let res = executor.execute(node, ctx).await;
        let _ = fwd_handle.await;

        match res {
            Ok(out) => {
                total_usage.add_assign(&out.usage);
                node_out = Some(out);
                break;
            }
            Err(NodeError::Cancelled) => {
                return Ok(SingleNodeOutcome {
                    status: NodeRunStatus::Cancelled,
                    outputs: BTreeMap::new(),
                    promoted: BTreeMap::new(),
                    gate_result: None,
                    usage: total_usage,
                    error: Some("节点执行被取消".to_string()),
                    artifacts_json: BTreeMap::new(),
                    git_head_sha,
                });
            }
            Err(err) => {
                last_err = Some(err.to_string());
                if retry_idx + 1 < max_attempts {
                    emit_flow_event(
                        engine.storage(),
                        run.id,
                        Some(&node.id),
                        FlowEventCategory::Lifecycle,
                        "node.retrying",
                        json!({ "retry": retry_idx + 1, "max_retries": node.policy.max_retries, "error": last_err }),
                    )
                    .await;
                }
            }
        }
    }

    let Some(mut out) = node_out else {
        let reason = last_err
            .clone()
            .unwrap_or_else(|| "节点执行失败".to_string());
        crate::phase_watchdog::record_node_failure_reason(
            engine.storage(),
            run.id,
            &node.id,
            attempt,
            &reason,
        )
        .await;
        return Ok(SingleNodeOutcome {
            status: NodeRunStatus::Failed,
            outputs: BTreeMap::new(),
            promoted: BTreeMap::new(),
            gate_result: Some(GateResult {
                decision: GateDecision::Fail,
                reason,
                ..Default::default()
            }),
            usage: total_usage,
            error: last_err,
            artifacts_json: BTreeMap::new(),
            git_head_sha,
        });
    };
    out.usage = total_usage;

    let artifacts_json =
        match collect_node_artifacts(engine, run.id, attempt, node, workspace_dir).await {
            Ok(map) => map,
            Err(err) => {
                return Ok(SingleNodeOutcome {
                    status: NodeRunStatus::Failed,
                    outputs: out.outputs,
                    promoted: BTreeMap::new(),
                    gate_result: Some(GateResult {
                        decision: GateDecision::Fail,
                        reason: err.to_string(),
                        ..Default::default()
                    }),
                    usage: out.usage,
                    error: Some(err.to_string()),
                    artifacts_json: BTreeMap::new(),
                    git_head_sha,
                });
            }
        };

    // 若 Agent 节点在执行期发起了动态能力扩展请求，则交由独立造工具编排器处理（双模式挂起或异步）。
    if let Some(cap_req) = out.capability_request.take() {
        return crate::capability_forge::handle_capability_request(
            engine,
            run,
            snapshot,
            node,
            attempt,
            cap_req,
            out.outputs,
            scope.promoted_variables,
            out.usage,
            artifacts_json,
            git_head_sha,
            global_vars,
        )
        .await;
    }

    if let Some(gate) = &out.gate_result
        && gate.decision == GateDecision::Human
    {
        let prompt = gate
            .action_required
            .as_deref()
            .unwrap_or(&gate.reason)
            .to_string();
        let kind = if gate.input_schema.is_empty() {
            InteractionKind::Approval
        } else {
            InteractionKind::Input
        };
        let mut redacted_outputs = out.outputs;
        for v in redacted_outputs.values_mut() {
            *v = redact_json_value(v);
        }
        return create_pending_interaction_outcome(
            engine,
            run,
            &node.id,
            kind,
            &prompt,
            json!({ "roles": [], "users": [] }),
            &gate.input_schema,
            node.policy.reject_to.as_deref(),
            redacted_outputs,
            scope.promoted_variables,
            Some(gate.clone()),
            out.usage,
            artifacts_json,
            git_head_sha,
            attempt,
        )
        .await;
    }

    let status = match out.gate_result.as_ref().map(|g| g.decision) {
        Some(GateDecision::Fail) => NodeRunStatus::Failed,
        _ => NodeRunStatus::Succeeded,
    };
    let err = if status == NodeRunStatus::Failed {
        let msg = out.gate_result.as_ref().map(|g| g.reason.clone());
        if let Some(ref m) = msg {
            crate::phase_watchdog::record_node_failure_reason(
                engine.storage(),
                run.id,
                &node.id,
                attempt,
                m,
            )
            .await;
        }
        msg
    } else {
        None
    };

    Ok(SingleNodeOutcome {
        status,
        outputs: out.outputs,
        promoted: scope.promoted_variables,
        gate_result: out.gate_result,
        usage: out.usage,
        error: err,
        artifacts_json,
        git_head_sha,
    })
}
