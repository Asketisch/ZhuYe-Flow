#![deny(warnings)]
//! 单步调度辅助：入边汇合就绪计算、Skipped 传播与节点完成态归并。

use std::collections::{BTreeMap, HashMap};

use chrono::Utc;
use flow_domain::{eval_skip_condition_strict, evaluate_join_readiness, redact_json_value};
use flow_protocol::{
    EdgeSpec, FlowEventCategory, GateDecision, NodeRunStatus, NodeSpec, TokenUsage, WorkflowIr,
};
use flow_storage::RunRow;
use serde_json::json;

use crate::EngineError;
use crate::WorkflowEngine;
use crate::node_exec::SingleNodeOutcome;
use crate::resume::{compute_route_for_node, mark_skipped_node};
use crate::rework::trigger_rework;
use crate::state::{
    RunRuntimeState, emit_flow_event, persist_node_run, record_node_outputs_in_vars,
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
                progressed = true;
            } else if !node.enabled && readiness == Some(true) {
                mark_skipped_node(engine, run, edges, state, node, "节点已禁用").await?;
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

/// 归并单个并发完成的节点产出，处理返工触发、产物缓存、路由激活与失败判定。
#[allow(clippy::too_many_arguments)]
pub async fn process_joined_outcome(
    engine: &WorkflowEngine,
    run: &RunRow,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    node_map: &HashMap<String, NodeSpec>,
    state: &mut RunRuntimeState,
    nid: String,
    attempt: i32,
    res: Result<SingleNodeOutcome, EngineError>,
) -> Result<Option<String>, EngineError> {
    let node_spec = node_map.get(&nid).expect("node exists");
    let outcome = match res {
        Ok(o) => o,
        Err(e) => {
            let msg = e.to_string();
            let tracker = state.nodes.entry(nid.clone()).or_default();
            tracker.status = NodeRunStatus::Failed;
            tracker.error = Some(msg.clone());
            let _ = persist_node_run(
                engine.storage(),
                run.id,
                &nid,
                attempt,
                tracker.rework_count,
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
            return Ok(Some(msg));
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
        let _ = persist_node_run(
            engine.storage(),
            run.id,
            &nid,
            attempt,
            rework_cnt,
            NodeRunStatus::Reworked,
            false,
            &outcome.outputs,
            Some(gate),
            None,
            &outcome.usage,
            Some(&gate.reason),
            None,
            Some(Utc::now()),
        )
        .await;

        if let Some(target) = &node_spec.policy.reject_to {
            trigger_rework(
                engine.storage(),
                run.id,
                ir,
                edges,
                state,
                &nid,
                target,
                &gate.reason,
                json!(gate.findings),
            )
            .await?;
            return Ok(None);
        }
        return Ok(Some(format!(
            "节点 `{nid}` 要求返工，但未配置 reject_to 目标: {}",
            gate.reason
        )));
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
    tracker.outputs = outcome.outputs;
    tracker.gate_result = outcome.gate_result.clone();
    tracker.route_decision = rd.clone();
    tracker.error = outcome.error.clone();

    persist_node_run(
        engine.storage(),
        run.id,
        &nid,
        attempt,
        tracker.rework_count,
        outcome.status,
        false,
        &tracker.outputs,
        outcome.gate_result.as_ref(),
        rd.as_ref(),
        &outcome.usage,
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

    if outcome.status == NodeRunStatus::Failed {
        let has_recovery = rd.as_ref().is_some_and(|r| !r.selected_targets.is_empty());
        if !has_recovery {
            return Ok(Some(
                outcome
                    .error
                    .unwrap_or_else(|| format!("节点 `{nid}` 执行失败")),
            ));
        }
    }

    Ok(None)
}
