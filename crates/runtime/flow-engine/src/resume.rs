#![deny(warnings)]
//! 审批挂起恢复、条件跳过计算、边路由决定与 `finally_nodes` 收尾队列。

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::Utc;
use flow_domain::select_outgoing_edges;
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    EdgeSpec, FlowEventCategory, GateDecision, GateResult, NodeKind, NodeRunStatus, NodeSpec,
    RouteDecision, TokenUsage, WorkflowIr, WorkflowSnapshot,
};
use flow_storage::{ApprovalRow, RunRow};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::node_exec::run_node_attempt;
use crate::rework::trigger_rework;
use crate::state::{
    RunRuntimeState, emit_flow_event, inject_finally_summary, persist_node_run,
    record_node_outputs_in_vars,
};
use crate::{EngineError, WorkflowEngine};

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
    let attempt = tracker.attempt;
    let rework_count = tracker.rework_count;
    tracker.status = NodeRunStatus::Skipped;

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

/// 在 Run 恢复执行前对账所有 `WaitingApproval` 节点并应用人工裁决（Approve / Guide / Reject）。
pub async fn reconcile_waiting_approvals(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    approvals: &[ApprovalRow],
    state: &mut RunRuntimeState,
) -> Result<Option<String>, EngineError> {
    for node in &ir.nodes {
        let is_waiting = state
            .nodes
            .get(&node.id)
            .is_some_and(|t| t.status == NodeRunStatus::WaitingApproval);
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
                finalize_resumed_pass(engine, run.id, &node.id, edges, state, None, "子工作流通过")
                    .await?;
                continue;
            } else if matches!(child_run.status.as_str(), "failed" | "cancelled") {
                return Ok(Some(format!(
                    "子工作流 `{child_id}` 已终止（{}）",
                    child_run.status
                )));
            }
        }

        let Some(app) = approvals
            .iter()
            .filter(|a| a.node_id == node.id)
            .max_by_key(|a| (a.created_at, a.lock_version))
        else {
            continue;
        };

        let node_reject_to = match &node.kind {
            NodeKind::Approval { reject_to, .. } => reject_to.clone(),
            _ => node.policy.reject_to.clone(),
        };

        match app.status.as_str() {
            "approved" => {
                finalize_resumed_pass(
                    engine,
                    run.id,
                    &node.id,
                    edges,
                    state,
                    app.feedback.as_deref(),
                    "人工审批通过",
                )
                .await?;
            }
            "guided" => {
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

                if let Some(target) = app.reject_to.clone().or(node_reject_to) {
                    trigger_rework(
                        engine.storage(),
                        run.id,
                        ir,
                        edges,
                        state,
                        &node.id,
                        &target,
                        &fb,
                        json!([]),
                    )
                    .await?;
                } else if matches!(&node.kind, NodeKind::Agent { .. }) {
                    engine
                        .storage()
                        .runs()
                        .mark_nodes_reworked(run.id, std::slice::from_ref(&node.id))
                        .await?;
                    if let Some(t) = state.nodes.get_mut(&node.id) {
                        t.status = NodeRunStatus::Pending;
                    }
                } else {
                    finalize_resumed_pass(
                        engine,
                        run.id,
                        &node.id,
                        edges,
                        state,
                        app.feedback.as_deref(),
                        "审批附带引导放行",
                    )
                    .await?;
                }
            }
            "rejected" => {
                let reason = app
                    .feedback
                    .clone()
                    .unwrap_or_else(|| "人工审批驳回".to_string());
                if let Some(target) = app.reject_to.clone().or(node_reject_to) {
                    trigger_rework(
                        engine.storage(),
                        run.id,
                        ir,
                        edges,
                        state,
                        &node.id,
                        &target,
                        &reason,
                        json!([]),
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

async fn finalize_resumed_pass(
    engine: &WorkflowEngine,
    run_id: uuid::Uuid,
    node_id: &str,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    feedback: Option<&str>,
    reason: &str,
) -> Result<(), EngineError> {
    let mut tracker = state.nodes.get(node_id).cloned().unwrap_or_default();
    tracker.status = NodeRunStatus::Succeeded;
    if let Some(fb) = feedback {
        tracker.outputs.insert("feedback".to_string(), json!(fb));
    }
    let gate = GateResult {
        decision: GateDecision::Pass,
        reason: reason.to_string(),
        action_required: None,
        summary: feedback.map(ToString::to_string),
        findings: vec![],
        route: vec![],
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
    record_node_outputs_in_vars(
        &mut state.variables,
        node_id,
        &tracker.outputs,
        &BTreeMap::new(),
    );
    persist_node_run(
        engine.storage(),
        run_id,
        node_id,
        tracker.attempt.max(1),
        tracker.rework_count,
        NodeRunStatus::Succeeded,
        false,
        &tracker.outputs,
        Some(&gate),
        rd.as_ref(),
        &TokenUsage::default(),
        None,
        None,
        Some(Utc::now()),
    )
    .await?;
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
