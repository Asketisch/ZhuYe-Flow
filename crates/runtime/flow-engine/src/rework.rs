#![deny(warnings)]
//! 返工回退（`reject_to`）与受控重算逻辑：重置下游态并将过期产物标记为 `stale`。

use chrono::Utc;
use flow_domain::compute_rework_reset_set;
use flow_protocol::{EdgeSpec, FlowEvent, FlowEventCategory, NodeRunStatus, WorkflowIr};
use flow_storage::{EventBus, PgStorage};
use serde_json::json;
use uuid::Uuid;

use crate::EngineError;
use crate::state::RunRuntimeState;

/// 触发回退至指定上游目标节点：检查返工上限、重置 DAG 子图、标旧产物并注入返工原因上下文。
#[allow(clippy::too_many_arguments)]
pub async fn trigger_rework(
    storage: &PgStorage,
    run_id: Uuid,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    source_node_id: &str,
    target_node_id: &str,
    reason: &str,
    findings_json: serde_json::Value,
) -> Result<(), EngineError> {
    let target_spec = ir
        .nodes
        .iter()
        .find(|n| n.id == target_node_id)
        .ok_or_else(|| {
            EngineError::Domain(format!(
                "返工目标节点 `{target_node_id}` 不存在于工作流定义中"
            ))
        })?;

    let reset_set = compute_rework_reset_set(ir, target_node_id);
    if reset_set.is_empty() {
        return Err(EngineError::Domain(format!(
            "无法计算从 `{target_node_id}` 出发的返工重置范围"
        )));
    }

    let cur_rework = state
        .nodes
        .get(target_node_id)
        .map_or(0, |t| t.rework_count);
    let source_policy_max = ir
        .nodes
        .iter()
        .find(|n| n.id == source_node_id)
        .map_or(0, |n| n.policy.max_reworks);
    let configured_limit = source_policy_max.max(target_spec.policy.max_reworks);
    let effective_limit = if configured_limit == 0 {
        3
    } else {
        configured_limit
    } as i32;
    if cur_rework >= effective_limit {
        return Err(EngineError::Domain(format!(
            "节点 `{target_node_id}` 返工次数已达上限（{cur_rework}/{effective_limit}），终止返工避免死循环"
        )));
    }

    let reset_ids: Vec<String> = reset_set.iter().cloned().collect();
    storage
        .runs()
        .mark_nodes_reworked(run_id, &reset_ids)
        .await?;
    storage
        .artifacts()
        .mark_stale_for_nodes(run_id, &reset_ids)
        .await?;

    for nid in &reset_ids {
        if let Some(tracker) = state.nodes.get_mut(nid) {
            if nid == target_node_id {
                tracker.rework_count += 1;
            }
            tracker.status = NodeRunStatus::Pending;
            tracker.outputs.clear();
            tracker.gate_result = None;
            tracker.route_decision = None;
            tracker.error = None;
        }
    }

    // 仅清除由被重置子图内部发出的出边激活快照，保留子图上游边界的既已激活状态
    for (idx, edge) in edges.iter().enumerate() {
        if reset_set.contains(&edge.source) {
            state.edge_activated.remove(&idx);
        }
    }

    // 注入返工上下文变量，供下游节点与 Agent 提示词读取修正依据
    let rework_slot = state
        .variables
        .entry("_rework".to_string())
        .or_insert_with(|| json!({}));
    if let serde_json::Value::Object(map) = rework_slot {
        map.insert(
            target_node_id.to_string(),
            json!({
                "from_node": source_node_id,
                "reason": reason,
                "findings": findings_json,
                "rework_count": cur_rework + 1,
            }),
        );
    }
    state
        .variables
        .insert("rework_reason".to_string(), json!(reason));
    state
        .variables
        .insert("rework_findings".to_string(), findings_json.clone());

    let bus = storage.event_bus();
    let _ = bus
        .publish(&FlowEvent {
            seq: 0,
            run_id,
            node_id: Some(source_node_id.to_string()),
            category: FlowEventCategory::Control,
            event_type: "node.rework_triggered".to_string(),
            payload: json!({
                "source_node": source_node_id,
                "target_node": target_node_id,
                "reset_nodes": reset_ids,
                "reason": reason,
            }),
            timestamp: Utc::now(),
        })
        .await;

    Ok(())
}
