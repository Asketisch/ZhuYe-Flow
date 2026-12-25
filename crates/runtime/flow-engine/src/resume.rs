#![deny(warnings)]
//! 审批/等待恢复放行、条件跳过计算、边路由决定与 `finally_nodes` 收尾队列。

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::Utc;
use flow_domain::redact_json_value;
use flow_domain::select_outgoing_edges;
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    EdgeSpec, FlowEventCategory, GateDecision, GateResult, NodeRunStatus, NodeSpec, RouteDecision,
    RunStatus, TokenUsage, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::node_exec::run_node_attempt;
pub use crate::reconcile::reconcile_waiting_interactions as reconcile_waiting_approvals;
use crate::state::{
    RunRuntimeState, emit_flow_event, inject_finally_summary, persist_node_run,
    persist_node_run_full, record_node_outputs_in_vars,
};
use crate::{EngineError, EngineOutcome, WorkflowEngine};

/// 根据节点门禁结果与产物 JSON 计算并记录全部出边的激活状态。
pub fn compute_route_for_node(
    node_id: &str,
    edges: &[EdgeSpec],
    succeeded: bool,
    gate: Option<&GateResult>,
    artifacts_json: &BTreeMap<String, Value>,
    edge_activated: &mut HashMap<usize, bool>,
) -> Option<RouteDecision> {
    let mut out_indices = Vec::new();
    let mut out_refs = Vec::new();
    for (idx, edge) in edges.iter().enumerate() {
        if edge.source == node_id {
            out_indices.push(idx);
            out_refs.push(edge);
        }
    }
    if out_refs.is_empty() {
        return None;
    }

    let routes = gate.map_or(&[][..], |g| g.route.as_slice());
    let selected_pos = select_outgoing_edges(&out_refs, succeeded, routes, artifacts_json);
    let mut selected_targets = Vec::new();
    let mut skipped_targets = Vec::new();

    for (pos, &edge_idx) in out_indices.iter().enumerate() {
        let is_selected = selected_pos.contains(&pos);
        edge_activated.insert(edge_idx, is_selected);
        let tgt = edges[edge_idx].target.clone();
        if is_selected {
            selected_targets.push(tgt);
        } else {
            skipped_targets.push(tgt);
        }
    }

    Some(RouteDecision {
        labels: routes.to_vec(),
        selected_targets,
        skipped_targets,
    })
}

/// 将不满足执行条件或已禁用的节点标记为 `Skipped`，并置灰全部出边。
pub async fn mark_skipped_node(
    engine: &WorkflowEngine,
    run: &RunRow,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    node: &NodeSpec,
    reason: &str,
) -> Result<(), EngineError> {
    let tracker = state.nodes.entry(node.id.clone()).or_default();
    tracker.attempt += 1;
    tracker.attempt_reserved = false;
    let attempt = tracker.attempt;
    let rework_count = tracker.rework_count;
    tracker.status = NodeRunStatus::Skipped;
    tracker.interaction_phase = None;

    for (idx, edge) in edges.iter().enumerate() {
        if edge.source == node.id {
            state.edge_activated.insert(idx, false);
        }
    }

    let now = Utc::now();
    let outputs = BTreeMap::from([("reason".to_string(), json!(reason))]);
    persist_node_run(
        engine.storage(),
        run.id,
        &node.id,
        attempt,
        rework_count,
        NodeRunStatus::Skipped,
        false,
        &outputs,
        None,
        None,
        &TokenUsage::default(),
        None,
        Some(now),
        Some(now),
    )
    .await?;

    emit_flow_event(
        engine.storage(),
        run.id,
        Some(&node.id),
        FlowEventCategory::Lifecycle,
        "node.skipped",
        json!({ "reason": reason }),
    )
    .await;
    Ok(())
}

/// 完成等待中（`WaitingApproval` / `WaitingInput` / `Paused` after）节点的放行：
/// 保留既有 Token 用量、节点产出、条件路由与暂存 `inject_variables` 提升变量。
#[allow(clippy::too_many_arguments)]
pub async fn finalize_resumed_pass(
    engine: &WorkflowEngine,
    run_id: uuid::Uuid,
    node_id: &str,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    feedback: Option<&str>,
    reason: &str,
    extra_outputs: BTreeMap<String, Value>,
    extra_promoted: BTreeMap<String, Value>,
) -> Result<(), EngineError> {
    let mut tracker = state.nodes.get(node_id).cloned().unwrap_or_default();
    tracker.status = NodeRunStatus::Succeeded;
    tracker.interaction_phase = None;
    tracker.attempt_reserved = false;
    for (k, v) in extra_outputs {
        tracker.outputs.insert(k, v);
    }
    if let Some(fb) = feedback {
        tracker.outputs.insert("feedback".to_string(), json!(fb));
    }

    let prev_gate = tracker.gate_result.take();
    let gate = GateResult {
        decision: GateDecision::Pass,
        reason: reason.to_string(),
        action_required: None,
        summary: feedback
            .map(ToString::to_string)
            .or_else(|| prev_gate.as_ref().and_then(|g| g.summary.clone())),
        jump_to: None,
        findings: prev_gate
            .as_ref()
            .map(|g| g.findings.clone())
            .unwrap_or_default(),
        route: prev_gate
            .as_ref()
            .map(|g| g.route.clone())
            .unwrap_or_default(),
        input_schema: vec![],
    };

    let rd = compute_route_for_node(
        node_id,
        edges,
        true,
        Some(&gate),
        &state.artifacts_json,
        &mut state.edge_activated,
    );
    tracker.gate_result = Some(gate.clone());
    tracker.route_decision = rd.clone();

    let mut promoted = BTreeMap::new();
    if let Some(Value::Object(pending_map)) = state.variables.get_mut("_pending_promoted")
        && let Some(Value::Object(saved)) = pending_map.remove(node_id)
    {
        for (k, v) in saved {
            promoted.insert(k, v);
        }
    }
    for (k, v) in extra_promoted {
        promoted.insert(k, v);
    }

    record_node_outputs_in_vars(&mut state.variables, node_id, &tracker.outputs, &promoted);
    persist_node_run_full(
        engine.storage(),
        run_id,
        node_id,
        tracker.attempt.max(1),
        tracker.rework_count,
        NodeRunStatus::Succeeded,
        false,
        None,
        tracker.git_head_sha.as_deref(),
        &tracker.outputs,
        Some(&gate),
        rd.as_ref(),
        &tracker.usage,
        None,
        None,
        Some(Utc::now()),
    )
    .await?;
    emit_flow_event(
        engine.storage(),
        run_id,
        Some(node_id),
        FlowEventCategory::Lifecycle,
        "node.succeeded",
        json!({
            "attempt": tracker.attempt.max(1),
            "route_decision": rd,
            "resumed": true,
        }),
    )
    .await;
    state.nodes.insert(node_id.to_string(), tracker);
    Ok(())
}

/// 顺序执行全部已启用的 `finally_nodes` 收尾节点（注入 `_workflow_history` 与 `_workflow_stats`）。
#[allow(clippy::too_many_arguments)]
pub async fn execute_finally_queue(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    state: &mut RunRuntimeState,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
    depth: u8,
    main_status: NodeRunStatus,
) -> Option<String> {
    if snapshot.workflow.finally_nodes.is_empty() {
        return None;
    }
    inject_finally_summary(
        &mut state.variables,
        &snapshot.workflow,
        &state.nodes,
        main_status,
        &state.usage_totals,
    );
    let mut finally_err = None;
    for fnode in &snapshot.workflow.finally_nodes {
        if !fnode.enabled {
            continue;
        }
        let started_at = Utc::now();
        let _ = persist_node_run(
            engine.storage(),
            run.id,
            &fnode.id,
            1,
            0,
            NodeRunStatus::Running,
            true,
            &BTreeMap::new(),
            None,
            None,
            &TokenUsage::default(),
            None,
            Some(started_at),
            None,
        )
        .await;

        let res = run_node_attempt(
            engine,
            run,
            snapshot,
            fnode,
            1,
            &state.variables,
            decrypted_env,
            workspace_dir,
            sandbox,
            cancel,
            depth,
        )
        .await;

        match res {
            Ok(out) => {
                state.usage_totals.add_assign(&out.usage);
                record_node_outputs_in_vars(
                    &mut state.variables,
                    &fnode.id,
                    &out.outputs,
                    &out.promoted,
                );
                let _ = persist_node_run(
                    engine.storage(),
                    run.id,
                    &fnode.id,
                    1,
                    0,
                    out.status,
                    true,
                    &out.outputs,
                    out.gate_result.as_ref(),
                    None,
                    &out.usage,
                    out.error.as_deref(),
                    Some(started_at),
                    Some(Utc::now()),
                )
                .await;
                if out.status == NodeRunStatus::Failed && finally_err.is_none() {
                    finally_err = out.error;
                }
            }
            Err(err) => {
                let msg = err.to_string();
                let _ = persist_node_run(
                    engine.storage(),
                    run.id,
                    &fnode.id,
                    1,
                    0,
                    NodeRunStatus::Failed,
                    true,
                    &BTreeMap::new(),
                    None,
                    None,
                    &TokenUsage::default(),
                    Some(&msg),
                    Some(started_at),
                    Some(Utc::now()),
                )
                .await;
                if finally_err.is_none() {
                    finally_err = Some(msg);
                }
            }
        }
    }
    finally_err
}

/// 处理 Run 挂起或终态收尾（执行 `finally_nodes`、预览归档、释放 Lease 与发射终态事件）。
#[allow(clippy::too_many_arguments)]
pub async fn finalize_run_outcome(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    state: &mut RunRuntimeState,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    _cancel: &CancellationToken,
    depth: u8,
    suspend_status: Option<RunStatus>,
    mut fatal_error: Option<String>,
) -> Result<EngineOutcome, EngineError> {
    if let Some(suspend) = suspend_status
        && matches!(
            suspend,
            RunStatus::Paused | RunStatus::WaitingInput | RunStatus::WaitingApproval
        )
    {
        let vars_json = redact_json_value(&json!(state.variables));
        let usage_json = json!(state.usage_totals);
        engine
            .storage()
            .runs()
            .finish_or_suspend_lease(
                run.id,
                &engine.config().worker_id,
                run.execution_generation,
                suspend,
                &vars_json,
                &usage_json,
                None,
            )
            .await?;
        emit_flow_event(
            engine.storage(),
            run.id,
            None,
            FlowEventCategory::Control,
            &format!("run.{}", suspend.as_str()),
            json!({}),
        )
        .await;
        return Ok(EngineOutcome {
            status: suspend,
            usage: state.usage_totals.clone(),
            error: None,
        });
    }

    let final_status = if suspend_status == Some(RunStatus::Cancelled) {
        RunStatus::Cancelled
    } else if fatal_error.is_some() {
        RunStatus::Failed
    } else {
        RunStatus::Succeeded
    };
    let main_node_status = match final_status {
        RunStatus::Succeeded => NodeRunStatus::Succeeded,
        RunStatus::Cancelled => NodeRunStatus::Cancelled,
        _ => NodeRunStatus::Failed,
    };

    // 主流程被取消时，必须向 finally_nodes 提供全新且带上限超时的取消令牌，否则收尾清理节点会被立即跳过。
    let finally_cancel = CancellationToken::new();
    let finally_fut = execute_finally_queue(
        engine,
        run,
        snapshot,
        state,
        decrypted_env,
        workspace_dir,
        sandbox,
        &finally_cancel,
        depth,
        main_node_status,
    );
    let finally_timeout = std::time::Duration::from_secs(300);
    let ferr_opt = match tokio::time::timeout(finally_timeout, finally_fut).await {
        Ok(ferr) => ferr,
        Err(_) => {
            finally_cancel.cancel();
            Some(format!(
                "finally_nodes 执行超时（{}s）",
                finally_timeout.as_secs()
            ))
        }
    };
    if let Some(ferr) = ferr_opt
        && fatal_error.is_none()
        && final_status == RunStatus::Succeeded
    {
        fatal_error = Some(ferr);
    }

    let resolved_final = if fatal_error.is_some() && final_status == RunStatus::Succeeded {
        RunStatus::Failed
    } else {
        final_status
    };
    if resolved_final == RunStatus::Succeeded {
        crate::preview_archive::archive_run_preview_if_enabled(
            engine.storage(),
            run,
            snapshot,
            workspace_dir,
        )
        .await;
    }

    let vars_json = redact_json_value(&json!(state.variables));
    let usage_json = json!(state.usage_totals);
    let updated = engine
        .storage()
        .runs()
        .finish_or_suspend_lease(
            run.id,
            &engine.config().worker_id,
            run.execution_generation,
            resolved_final,
            &vars_json,
            &usage_json,
            fatal_error.as_deref(),
        )
        .await?;
    if updated {
        emit_flow_event(
            engine.storage(),
            run.id,
            None,
            FlowEventCategory::Lifecycle,
            "run.finished",
            json!({
                "status": resolved_final.as_str(),
                "error": fatal_error,
                "usage": state.usage_totals,
            }),
        )
        .await;
    }

    Ok(EngineOutcome {
        status: resolved_final,
        usage: state.usage_totals.clone(),
        error: fatal_error,
    })
}
