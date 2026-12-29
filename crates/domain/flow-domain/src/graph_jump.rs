//! DAG 拓扑前置节点计算、跳转目标校验与影响子图范围分析。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use flow_protocol::WorkflowIr;
use serde_json::Value;

use crate::graph::{GraphValidationError, compute_rework_reset_set, resolve_effective_edges};

/// 沿有效有向边反向 BFS 计算节点 `node_id` 的所有严格拓扑前置节点（祖先）及最短跳数距离。
///
/// 返回 `BTreeMap<前置节点ID, 逆向跳数>`（直接前驱距离为 `1`，不包含 `node_id` 自身）。
pub fn compute_predecessors(ir: &WorkflowIr, node_id: &str) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    if !ir.nodes.iter().any(|n| n.id == node_id) {
        return result;
    }

    let edges = resolve_effective_edges(ir);
    let mut rev_adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &edges {
        rev_adj
            .entry(edge.target.as_str())
            .or_default()
            .push(edge.source.as_str());
    }

    let mut queue = VecDeque::new();
    let mut visited = BTreeSet::new();
    visited.insert(node_id);
    queue.push_back((node_id, 0usize));

    while let Some((cur, dist)) = queue.pop_front() {
        if let Some(parents) = rev_adj.get(cur) {
            for &parent in parents {
                if visited.insert(parent) {
                    let next_dist = dist + 1;
                    result.insert(parent.to_string(), next_dist);
                    queue.push_back((parent, next_dist));
                }
            }
        }
    }

    result
}

/// 校验从 `source_node_id` 跳转到 `target_node_id` 的拓扑合法性与白名单策略。
///
/// 规则：
/// 1. `target_node_id` 必须存在于工作流主节点集合中；
/// 2. 目标必须是 `source_node_id` 自身（原地重跑）或其 DAG 严格拓扑前置节点；
/// 3. 若 `enforce_allowlist` 为真且源节点配置了非空 `allowed_jump_targets`，目标必须位于白名单内。
pub fn validate_jump_target(
    ir: &WorkflowIr,
    source_node_id: &str,
    target_node_id: &str,
    enforce_allowlist: bool,
) -> Result<(), GraphValidationError> {
    let Some(source_node) = ir.nodes.iter().find(|n| n.id == source_node_id) else {
        return Err(GraphValidationError::UnknownEdgeNode(
            source_node_id.to_string(),
        ));
    };

    if !ir.nodes.iter().any(|n| n.id == target_node_id) {
        return Err(GraphValidationError::UnknownRejectTarget {
            node_id: source_node_id.to_string(),
            target: target_node_id.to_string(),
        });
    }

    if target_node_id != source_node_id {
        let preds = compute_predecessors(ir, source_node_id);
        if !preds.contains_key(target_node_id) {
            return Err(GraphValidationError::InvalidJumpTarget {
                node_id: source_node_id.to_string(),
                target: target_node_id.to_string(),
                reason: format!(
                    "目标节点 `{target_node_id}` 不是 `{source_node_id}` 的拓扑前置节点（禁止跳向下游或无关平行分支）"
                ),
            });
        }
    }

    if enforce_allowlist
        && !source_node.policy.allowed_jump_targets.is_empty()
        && !source_node
            .policy
            .allowed_jump_targets
            .iter()
            .any(|t| t == target_node_id)
    {
        return Err(GraphValidationError::InvalidJumpTarget {
            node_id: source_node_id.to_string(),
            target: target_node_id.to_string(),
            reason: format!(
                "目标节点 `{target_node_id}` 不在 `{source_node_id}` 允许的跳转白名单 allowed_jump_targets 内"
            ),
        });
    }

    Ok(())
}

/// 计算回跳至 `target_node_id` 后将被重置为 `reworked` 的下游子图节点集合。
pub fn compute_jump_impact(ir: &WorkflowIr, target_node_id: &str) -> BTreeSet<String> {
    compute_rework_reset_set(ir, target_node_id)
}

/// 清理 `variables` 中属于被重置子图节点的旧节点输出、JSON 产物缓存与过期引导态。
///
/// 保留未受影响并行分支的数据，避免上游或无关分支的既有输出被误删。
pub fn cleanup_reset_subgraph_variables(
    vars: &mut BTreeMap<String, Value>,
    ir: &WorkflowIr,
    reset_ids: &BTreeSet<String>,
) {
    if reset_ids.is_empty() {
        return;
    }

    if let Some(Value::Object(nodes_map)) = vars.get_mut("nodes") {
        for nid in reset_ids {
            nodes_map.remove(nid);
        }
    }

    // 收集被重置节点所声明的 JSON 产物逻辑名并从 _artifacts_json 中移除
    let mut stale_artifact_names: BTreeSet<&str> = BTreeSet::new();
    for node in &ir.nodes {
        if reset_ids.contains(&node.id) {
            for art in &node.artifact_outputs {
                stale_artifact_names.insert(art.name.as_str());
            }
        }
    }
    if !stale_artifact_names.is_empty()
        && let Some(Value::Object(arts_map)) = vars.get_mut("_artifacts_json")
    {
        for name in stale_artifact_names {
            arts_map.remove(name);
        }
    }

    for slot_key in ["_pending_promoted", "_rework", "_guidance", "_node_inputs"] {
        if let Some(Value::Object(map)) = vars.get_mut(slot_key) {
            for nid in reset_ids {
                map.remove(nid);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::{
        EdgeCondition, EdgeSpec, NodeExecutionPolicy, NodeKind, NodeSpec, WorkflowMetadata,
    };

    fn task(id: &str) -> NodeSpec {
        NodeSpec {
            id: id.to_string(),
            title: id.to_string(),
            kind: NodeKind::Task {
                executor: "shell".to_string(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: NodeExecutionPolicy::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        }
    }

    fn diamond_ir() -> WorkflowIr {
        // a -> b -> d
        // a -> c -> d
        // e (独立并行根分支)
        WorkflowIr {
            schema_version: "v1".to_string(),
            key: "diamond".to_string(),
            name: "diamond".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            requirements: vec![],
            defaults: BTreeMap::new(),
            sandbox: Default::default(),
            nodes: vec![task("a"), task("b"), task("c"), task("d"), task("e")],
            edges: vec![
                EdgeSpec {
                    id: None,
                    source: "a".into(),
                    target: "b".into(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: None,
                    source: "a".into(),
                    target: "c".into(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: None,
                    source: "b".into(),
                    target: "d".into(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: None,
                    source: "c".into(),
                    target: "d".into(),
                    condition: EdgeCondition::OnSuccess,
                },
            ],
            finally_nodes: vec![],
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        }
    }

    #[test]
    fn predecessors_and_jump_validation_enforce_dag_ancestry() {
        let mut ir = diamond_ir();
        let preds_d = compute_predecessors(&ir, "d");
        assert_eq!(preds_d.get("b"), Some(&1));
        assert_eq!(preds_d.get("c"), Some(&1));
        assert_eq!(preds_d.get("a"), Some(&2));
        assert!(!preds_d.contains_key("e"));
        assert!(!preds_d.contains_key("d"));

        // 合法前置与自身
        assert!(validate_jump_target(&ir, "d", "a", false).is_ok());
        assert!(validate_jump_target(&ir, "d", "d", false).is_ok());

        // 禁止跳向平行无关节点或下游节点
        assert!(matches!(
            validate_jump_target(&ir, "d", "e", false),
            Err(GraphValidationError::InvalidJumpTarget { .. })
        ));
        assert!(matches!(
            validate_jump_target(&ir, "b", "d", false),
            Err(GraphValidationError::InvalidJumpTarget { .. })
        ));
        assert!(matches!(
            validate_jump_target(&ir, "b", "c", false),
            Err(GraphValidationError::InvalidJumpTarget { .. })
        ));

        // 白名单约束仅在 enforce_allowlist=true 时生效
        ir.nodes[3].policy.allowed_jump_targets = vec!["b".to_string()];
        assert!(validate_jump_target(&ir, "d", "b", true).is_ok());
        assert!(matches!(
            validate_jump_target(&ir, "d", "a", true),
            Err(GraphValidationError::InvalidJumpTarget { .. })
        ));
        assert!(validate_jump_target(&ir, "d", "a", false).is_ok());
    }
}
