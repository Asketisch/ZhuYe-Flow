#![deny(warnings)]
//! 单步调度辅助：入边汇合就绪计算、Skipped 传播与节点完成态归并。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use flow_domain::{eval_skip_condition_strict, evaluate_join_readiness, redact_json_value};
use flow_protocol::{
    EdgeSpec, FlowEventCategory, GateDecision, NodeRunStatus, NodeSpec, TokenUsage, WorkflowIr,
};
use flow_storage::RunRow;
use serde_json::{Value, json};

use crate::EngineError;
use crate::WorkflowEngine;
use crate::interaction::apply_after_interaction_if_needed;
use crate::manager_agent::FailedNodeContext;
use crate::node_exec::SingleNodeOutcome;
use crate::report_cache::{
    BuildReportParams, RunReportCache, record_node_report_if_enabled, record_skip_report_if_enabled,
};
use crate::resume::{compute_route_for_node, mark_skipped_node};
use crate::rework::{JumpRequestOptions, JumpTriggerSource, trigger_jump_back};
use crate::state::{
    RunRuntimeState, emit_flow_event, persist_node_run, persist_node_run_full,
    record_node_outputs_in_vars,
};

fn collect_upstream_states(
    node_id: &str,
    edges: &[EdgeSpec],
    state: &RunRuntimeState,
) -> Vec<(NodeRunStatus, bool)> {
    edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.target == node_id)
        .map(|(idx, e)| {
            let ust = state
                .nodes
                .get(&e.source)
                .map_or(NodeRunStatus::Pending, |t| t.status);
            let act = state.edge_activated.get(&idx).copied().unwrap_or(false);
            (ust, act)
        })
        .collect()
}

/// 传播上游分支未命中或已禁用节点，并收集本轮全部就绪可执行节点。
pub async fn propagate_and_collect_ready(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    mut report_cache: Option<&mut RunReportCache>,
) -> Result<(Vec<NodeSpec>, Option<String>), EngineError> {
    loop {
        let mut progressed = false;
        for node in &ir.nodes {
            let st = state
                .nodes
                .get(&node.id)
                .map_or(NodeRunStatus::Pending, |t| t.status);
            if st != NodeRunStatus::Pending {
                continue;
            }
            let upstream = collect_upstream_states(&node.id, edges, state);
            let readiness = evaluate_join_readiness(node.join_rule, &upstream);
            if readiness == Some(false) {
                mark_skipped_node(engine, run, edges, state, node, "上游分支条件未命中").await?;
                let t = state.nodes.get(&node.id);
                record_skip_report_if_enabled(
                    engine.storage(),
                    run.id,
                    node,
                    t.map_or(1, |x| x.attempt),
                    t.map_or(0, |x| x.rework_count),
                    "上游分支条件未命中",
                    report_cache.as_deref_mut(),
                )
                .await;
                progressed = true;
            } else if !node.enabled && readiness == Some(true) {
                mark_skipped_node(engine, run, edges, state, node, "节点已禁用").await?;
                let t = state.nodes.get(&node.id);
                record_skip_report_if_enabled(
                    engine.storage(),
                    run.id,
                    node,
                    t.map_or(1, |x| x.attempt),
                    t.map_or(0, |x| x.rework_count),
                    "节点已禁用",
                    report_cache.as_deref_mut(),
                )
                .await;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    let mut ready = Vec::new();
    for node in &ir.nodes {
        let st = state
            .nodes
            .get(&node.id)
            .map_or(NodeRunStatus::Pending, |t| t.status);
        if st != NodeRunStatus::Pending {
            continue;
        }
        let upstream = collect_upstream_states(&node.id, edges, state);
        if evaluate_join_readiness(node.join_rule, &upstream) == Some(true) {
            match eval_skip_condition_strict(node.skip_condition.as_deref(), &state.variables) {
                Ok(true) => {
                    mark_skipped_node(
                        engine,
                        run,
                        edges,
                        state,
                        node,
                        "满足 skip_condition 条件跳过",
                    )
                    .await?;
                    let t = state.nodes.get(&node.id);
                    record_skip_report_if_enabled(
                        engine.storage(),
                        run.id,
                        node,
                        t.map_or(1, |x| x.attempt),
                        t.map_or(0, |x| x.rework_count),
                        "满足 skip_condition 条件跳过",
                        report_cache.as_deref_mut(),
                    )
                    .await;
                }
                Ok(false) => ready.push(node.clone()),
                Err(e) => {
                    return Ok((
                        vec![],
                        Some(format!("节点 {} 跳过条件模板报错: {e}", node.id)),
                    ));
                }
            }
        }
    }

    Ok((ready, None))
}

/// 归并单个并发完成的节点产出，处理动态/静态返工跳转、执行后交互挂起、产物缓存、双态汇报缓存与失败判定。
#[allow(clippy::too_many_arguments)]
pub async fn process_joined_outcome(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    node_map: &HashMap<String, NodeSpec>,
    state: &mut RunRuntimeState,
    batch_reset_nodes: &mut BTreeSet<String>,
    nid: String,
    attempt: i32,
    res: Result<SingleNodeOutcome, EngineError>,
    mut report_cache: Option<&mut RunReportCache>,
) -> Result<Option<FailedNodeContext>, EngineError> {
    if batch_reset_nodes.contains(&nid) {
        return Ok(None);
    }

    let node_spec = node_map.get(&nid).expect("node exists");
    let outcome = match res {
        Ok(o) => o,
        Err(e) => {
            let msg = e.to_string();
            let tracker = state.nodes.entry(nid.clone()).or_default();
            tracker.status = NodeRunStatus::Failed;
            tracker.error = Some(msg.clone());
            let rework_cnt = tracker.rework_count;
            let started_at = tracker.started_at;
            let _ = persist_node_run(
                engine.storage(),
                run.id,
                &nid,
                attempt,
                rework_cnt,
                NodeRunStatus::Failed,
                false,
                &BTreeMap::new(),
                None,
                None,
                &TokenUsage::default(),
                Some(&msg),
                None,
                Some(Utc::now()),
            )
            .await;
            let report_seq = record_node_report_if_enabled(
                engine.storage(),
                run.id,
                BuildReportParams {
                    node: node_spec,
                    attempt,
                    rework_count: rework_cnt,
                    node_status: NodeRunStatus::Failed,
                    handled_by: None,
                    started_at,
                    outputs: &BTreeMap::new(),
                    error: Some(&msg),
                    fallback_summary: "节点执行异常",
                },
                report_cache.as_deref_mut(),
            )
            .await;
            return Ok(Some(FailedNodeContext {
                node_id: nid,
                title: node_spec.title.clone(),
                attempt,
                error: msg,
                gate_result: None,
                report_seq,
            }));
        }
    };

    state.usage_totals.add_assign(&outcome.usage);
    for (k, v) in outcome.artifacts_json {
        state.artifacts_json.insert(k, v);
    }
    if !state.artifacts_json.is_empty() {
        state.variables.insert(
            "_artifacts_json".to_string(),
            redact_json_value(&json!(state.artifacts_json)),
        );
    }

    if let Some(gate) = &outcome.gate_result
        && gate.decision == GateDecision::Rework
    {
        let rework_cnt = state.nodes.get(&nid).map_or(0, |t| t.rework_count);
        let _ = persist_node_run_full(
            engine.storage(),
            run.id,
            &nid,
            attempt,
            rework_cnt,
            NodeRunStatus::Reworked,
            false,
            None,
            outcome.git_head_sha.as_deref(),
            &outcome.outputs,
            Some(gate),
            None,
            &outcome.usage,
            Some(&gate.reason),
            None,
            Some(Utc::now()),
        )
        .await;

        let target_opt = gate
            .jump_to
            .as_deref()
            .or(node_spec.policy.reject_to.as_deref());
        if let Some(target) = target_opt {
            let reset_ids = trigger_jump_back(
                engine.storage(),
                run.id,
                ir,
                edges,
                state,
                &nid,
                target,
                &gate.reason,
                json!(gate.findings),
                JumpRequestOptions {
                    source: Some(JumpTriggerSource::AutoGate),
                    ..Default::default()
                },
            )
            .await?;
            for rid in reset_ids {
                batch_reset_nodes.insert(rid);
            }
            return Ok(None);
        }
        return Ok(Some(FailedNodeContext {
            node_id: nid.clone(),
            title: node_spec.title.clone(),
            attempt,
            error: format!(
                "节点 `{nid}` 要求返工，但既未返回 jump_to 也未配置 reject_to 目标: {}",
                gate.reason
            ),
            gate_result: Some(gate.clone()),
            report_seq: None,
        }));
    }

    // 处理执行期挂起等待（Approval 节点或 GateDecision::Human）
    if matches!(
        outcome.status,
        NodeRunStatus::WaitingApproval | NodeRunStatus::WaitingInput
    ) {
        if !outcome.promoted.is_empty() {
            let slot = state
                .variables
                .entry("_pending_promoted".to_string())
                .or_insert_with(|| json!({}));
            if let Value::Object(map) = slot {
                map.insert(nid.clone(), redact_json_value(&json!(outcome.promoted)));
            }
        }
        let tracker = state.nodes.entry(nid.clone()).or_default();
        tracker.status = outcome.status;
        tracker.interaction_phase = Some("during".to_string());
        tracker.outputs = outcome.outputs;
        tracker.gate_result = outcome.gate_result.clone();
        tracker.route_decision = None;
        tracker.error = None;
        tracker.usage.add_assign(&outcome.usage);
        if outcome.git_head_sha.is_some() {
            tracker.git_head_sha = outcome.git_head_sha.clone();
        }
        persist_node_run_full(
            engine.storage(),
            run.id,
            &nid,
            attempt,
            tracker.rework_count,
            outcome.status,
            false,
            Some("during"),
            tracker.git_head_sha.as_deref(),
            &tracker.outputs,
            outcome.gate_result.as_ref(),
            None,
            &tracker.usage,
            None,
            None,
            None,
        )
        .await?;
        return Ok(None);
    }

    // 处理执行后断点与结构化等待输入（after_input / pause_after / runtime_breakpoints.after）
    if outcome.status == NodeRunStatus::Succeeded
        && apply_after_interaction_if_needed(
            engine,
            run,
            node_spec,
            state,
            attempt,
            outcome.outputs.clone(),
            outcome.promoted.clone(),
            outcome.gate_result.clone(),
            outcome.usage.clone(),
            outcome.git_head_sha.clone(),
        )
        .await?
    {
        return Ok(None);
    }

    let rd = if matches!(
        outcome.status,
        NodeRunStatus::Succeeded | NodeRunStatus::Failed
    ) {
        compute_route_for_node(
            &nid,
            edges,
            outcome.status == NodeRunStatus::Succeeded,
            outcome.gate_result.as_ref(),
            &state.artifacts_json,
            &mut state.edge_activated,
        )
    } else {
        None
    };

    record_node_outputs_in_vars(
        &mut state.variables,
        &nid,
        &outcome.outputs,
        &outcome.promoted,
    );

    let tracker = state.nodes.entry(nid.clone()).or_default();
    tracker.status = outcome.status;
    tracker.interaction_phase = None;
    tracker.outputs = outcome.outputs;
    tracker.gate_result = outcome.gate_result.clone();
    tracker.route_decision = rd.clone();
    tracker.error = outcome.error.clone();
    tracker.usage.add_assign(&outcome.usage);
    if outcome.git_head_sha.is_some() {
        tracker.git_head_sha = outcome.git_head_sha;
    }

    persist_node_run_full(
        engine.storage(),
        run.id,
        &nid,
        attempt,
        tracker.rework_count,
        outcome.status,
        false,
        None,
        tracker.git_head_sha.as_deref(),
        &tracker.outputs,
        outcome.gate_result.as_ref(),
        rd.as_ref(),
        &tracker.usage,
        outcome.error.as_deref(),
        None,
        Some(Utc::now()),
    )
    .await?;

    emit_flow_event(
        engine.storage(),
        run.id,
        Some(&nid),
        FlowEventCategory::Lifecycle,
        &format!("node.{}", outcome.status.as_str()),
        json!({
            "attempt": attempt,
            "route_decision": rd,
            "error": outcome.error,
        }),
    )
    .await;

    let has_recovery = outcome.status == NodeRunStatus::Failed
        && rd.as_ref().is_some_and(|r| !r.selected_targets.is_empty());
    let report_seq = if matches!(
        outcome.status,
        NodeRunStatus::Succeeded | NodeRunStatus::Failed
    ) {
        let tracker_ref = state.nodes.get(&nid);
        let empty_outputs = BTreeMap::new();
        record_node_report_if_enabled(
            engine.storage(),
            run.id,
            BuildReportParams {
                node: node_spec,
                attempt,
                rework_count: tracker_ref.map_or(0, |t| t.rework_count),
                node_status: outcome.status,
                handled_by: has_recovery.then_some("on_failure_edge"),
                started_at: tracker_ref.and_then(|t| t.started_at),
                outputs: tracker_ref.map_or(&empty_outputs, |t| &t.outputs),
                error: outcome.error.as_deref(),
                fallback_summary: if outcome.status == NodeRunStatus::Succeeded {
                    "节点执行成功"
                } else {
                    "节点执行失败"
                },
            },
            report_cache,
        )
        .await
    } else {
        None
    };

    if outcome.status == NodeRunStatus::Failed && !has_recovery {
        return Ok(Some(FailedNodeContext {
            node_id: nid.clone(),
            title: node_spec.title.clone(),
            attempt,
            error: outcome
                .error
                .unwrap_or_else(|| format!("节点 `{nid}` 执行失败")),
            gate_result: outcome.gate_result,
            report_seq,
        }));
    }

    Ok(None)
}
