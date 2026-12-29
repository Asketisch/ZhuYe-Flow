//! 工作流 DAG 图校验、隐式顺序边推演、条件评估与返工子图计算。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use flow_protocol::{EdgeCondition, EdgeSpec, JoinRule, NodeKind, NodeRunStatus, WorkflowIr};
use thiserror::Error;

/// 工作流拓扑与约束校验错误。
#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphValidationError {
    #[error("工作流至少需要包含一个主节点")]
    EmptyWorkflow,
    #[error("存在重复节点标识: {0}")]
    DuplicateNodeId(String),
    #[error("边引用了不存在的节点: {0}")]
    UnknownEdgeNode(String),
    #[error("返工目标节点不存在: {node_id} -> {target}")]
    UnknownRejectTarget { node_id: String, target: String },
    #[error("非法的跳转目标 ({node_id} -> {target}): {reason}")]
    InvalidJumpTarget {
        node_id: String,
        target: String,
        reason: String,
    },
    #[error("检测到非法有向环: {0}")]
    CycleDetected(String),
    #[error("沙箱配置无效: {0}")]
    InvalidSandboxConfig(String),
    #[error("管理 Agent 配置无效: {0}")]
    InvalidManagerConfig(String),
}

/// 当显式 `edges` 为空时，按 `nodes` 列表顺序生成默认线性执行边。
pub fn resolve_effective_edges(ir: &WorkflowIr) -> Vec<EdgeSpec> {
    if !ir.edges.is_empty() || ir.nodes.len() <= 1 {
        return ir.edges.clone();
    }
    ir.nodes
        .windows(2)
        .enumerate()
        .map(|(idx, pair)| EdgeSpec {
            id: Some(format!("auto-edge-{idx}")),
            source: pair[0].id.clone(),
            target: pair[1].id.clone(),
            condition: EdgeCondition::OnSuccess,
        })
        .collect()
}

/// 校验 [`WorkflowIr`] 的节点唯一性、边端点、返工目标及无环约束。
pub fn validate_workflow_ir(ir: &WorkflowIr) -> Result<(), GraphValidationError> {
    if ir.nodes.is_empty() {
        return Err(GraphValidationError::EmptyWorkflow);
    }
    if let Err(err) = crate::sandbox_policy::validate_sandbox_spec(&ir.sandbox, false) {
        return Err(GraphValidationError::InvalidSandboxConfig(err));
    }
    for node in ir.nodes.iter().chain(ir.finally_nodes.iter()) {
        if let Some(patch) = &node.sandbox
            && let Err(err) =
                crate::sandbox_policy::validate_sandbox_override(&ir.sandbox, patch, false)
        {
            return Err(GraphValidationError::InvalidSandboxConfig(format!(
                "节点 `{}` 沙箱覆写无效: {err}",
                node.id
            )));
        }
    }

    let mut ids = BTreeSet::new();
    for node in &ir.nodes {
        if node.id == crate::manager_policy::MANAGER_NODE_ID {
            return Err(GraphValidationError::InvalidManagerConfig(format!(
                "节点标识 `{}` 为管理 Agent 保留名称，禁止用作工作流节点 ID",
                node.id
            )));
        }
        if !ids.insert(node.id.as_str()) {
            return Err(GraphValidationError::DuplicateNodeId(node.id.clone()));
        }
    }

    let mut finally_ids = BTreeSet::new();
    for node in &ir.finally_nodes {
        if node.id == crate::manager_policy::MANAGER_NODE_ID {
            return Err(GraphValidationError::InvalidManagerConfig(format!(
                "节点标识 `{}` 为管理 Agent 保留名称，禁止用作 finally 节点 ID",
                node.id
            )));
        }
        if ids.contains(node.id.as_str()) || !finally_ids.insert(node.id.as_str()) {
            return Err(GraphValidationError::DuplicateNodeId(node.id.clone()));
        }
    }

    let edges = resolve_effective_edges(ir);
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &edges {
        if !ids.contains(edge.source.as_str()) {
            return Err(GraphValidationError::UnknownEdgeNode(edge.source.clone()));
        }
        if !ids.contains(edge.target.as_str()) {
            return Err(GraphValidationError::UnknownEdgeNode(edge.target.clone()));
        }
        adj.entry(edge.source.as_str())
            .or_default()
            .push(edge.target.as_str());
    }

    for node in &ir.nodes {
        if let Some(target) = &node.policy.reject_to
            && !ids.contains(target.as_str())
        {
            return Err(GraphValidationError::UnknownRejectTarget {
                node_id: node.id.clone(),
                target: target.clone(),
            });
        }
        if let NodeKind::Approval {
            reject_to: Some(target),
            ..
        } = &node.kind
            && !ids.contains(target.as_str())
        {
            return Err(GraphValidationError::UnknownRejectTarget {
                node_id: node.id.clone(),
                target: target.clone(),
            });
        }
    }

    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack = Vec::new();
    for id in &ids {
        if state.get(id).copied().unwrap_or(0) == 0
            && let Some(cycle) = dfs_cycle(id, &adj, &mut state, &mut stack)
        {
            return Err(GraphValidationError::CycleDetected(cycle.join(" -> ")));
        }
    }

    // 在确认无环后，校验所有静态返工目标与跳转白名单均严格属于拓扑前置节点（或自身）
    for node in &ir.nodes {
        for allowed in &node.policy.allowed_jump_targets {
            crate::graph_jump::validate_jump_target(ir, &node.id, allowed, false)?;
        }
        if let Some(target) = &node.policy.reject_to {
            crate::graph_jump::validate_jump_target(ir, &node.id, target, true)?;
        }
        if let NodeKind::Approval {
            reject_to: Some(target),
            ..
        } = &node.kind
        {
            crate::graph_jump::validate_jump_target(ir, &node.id, target, true)?;
        }
    }

    crate::manager_policy::validate_manager_spec(ir)?;

    Ok(())
}

/// 计算最坏情况执行总步数预算（节点基数 + 返工与自纠错次数上限之和）。
pub fn worst_case_step_budget(ir: &WorkflowIr) -> u64 {
    let mut total = ir.nodes.len() as u64 + ir.finally_nodes.len() as u64;
    for n in &ir.nodes {
        total = total.saturating_add(u64::from(n.policy.max_reworks));
        if let NodeKind::Agent {
            self_loop: Some(sl),
            ..
        } = &n.kind
            && sl.enabled
        {
            total = total.saturating_add(u64::from(sl.max_iterations));
        }
    }
    total
}

/// 计算从返工目标 `target` 出发在 DAG 中可达的所有需要重置的节点集合。
pub fn compute_rework_reset_set(ir: &WorkflowIr, target: &str) -> BTreeSet<String> {
    let edges = resolve_effective_edges(ir);
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &edges {
        adj.entry(e.source.as_str())
            .or_default()
            .push(e.target.as_str());
    }
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    if ir.nodes.iter().any(|n| n.id == target) {
        visited.insert(target.to_string());
        queue.push_back(target);
    }
    while let Some(cur) = queue.pop_front() {
        if let Some(nexts) = adj.get(cur) {
            for &nxt in nexts {
                if visited.insert(nxt.to_string()) {
                    queue.push_back(nxt);
                }
            }
        }
    }
    visited
}

/// 评估上游节点出边集合，返回 `(被激活边下标列表, 是否为条件路由且命中情况)`。
pub fn select_outgoing_edges(
    edges: &[&EdgeSpec],
    source_succeeded: bool,
    emitted_routes: &[String],
    artifacts_json: &BTreeMap<String, serde_json::Value>,
) -> Vec<usize> {
    let mut matched_conditional = Vec::new();
    let mut unconditional = Vec::new();
    let mut default_idx = Vec::new();

    for (idx, edge) in edges.iter().enumerate() {
        match &edge.condition {
            EdgeCondition::Always => unconditional.push(idx),
            EdgeCondition::OnSuccess => {
                if source_succeeded {
                    unconditional.push(idx);
                }
            }
            EdgeCondition::OnFailure => {
                if !source_succeeded {
                    matched_conditional.push(idx);
                }
            }
            EdgeCondition::RouteLabel { values } => {
                if source_succeeded && values.iter().any(|v| emitted_routes.contains(v)) {
                    matched_conditional.push(idx);
                }
            }
            EdgeCondition::ArtifactPointer {
                artifact,
                pointer,
                equals,
            } => {
                if source_succeeded
                    && let Some(doc) = artifacts_json.get(artifact)
                    && doc.pointer(pointer) == Some(equals)
                {
                    matched_conditional.push(idx);
                }
            }
            EdgeCondition::Default => {
                if source_succeeded {
                    default_idx.push(idx);
                }
            }
        }
    }

    let mut selected = unconditional;
    if !matched_conditional.is_empty() {
        selected.extend(matched_conditional);
    } else if !default_idx.is_empty() {
        selected.extend(default_idx);
    }
    selected
}

/// 根据入边激活状态和节点 `JoinRule` 决定：`Some(true)` 可运行，`Some(false)` 应跳过，`None` 继续等待上游。
pub fn evaluate_join_readiness(
    join_rule: JoinRule,
    upstream_states: &[(NodeRunStatus, bool)], // (上游节点状态, 对应边是否被激活)
) -> Option<bool> {
    if upstream_states.is_empty() {
        return Some(true);
    }
    // 返工重置中的上游节点（Reworked）尚未重新产出结果，必须继续等待。
    let any_pending = upstream_states.iter().any(|(st, _)| {
        matches!(
            st,
            NodeRunStatus::Pending
                | NodeRunStatus::Running
                | NodeRunStatus::Paused
                | NodeRunStatus::WaitingInput
                | NodeRunStatus::WaitingApproval
                | NodeRunStatus::WaitingCapability
                | NodeRunStatus::WaitingSubflow
                | NodeRunStatus::Reworked
        )
    });
    if any_pending {
        return None;
    }

    // 当上游成功或失败且对应边被激活（如 OnFailure / Always）时，视该入边已满足触发条件。
    let edge_satisfied = |st: NodeRunStatus, active: bool| {
        active && matches!(st, NodeRunStatus::Succeeded | NodeRunStatus::Failed)
    };

    match join_rule {
        JoinRule::AllSuccess => {
            let all_ok = upstream_states
                .iter()
                .all(|(st, active)| edge_satisfied(*st, *active));
            Some(all_ok)
        }
        JoinRule::NoneFailedMinOneSuccess => {
            let any_failed = upstream_states.iter().any(|(st, active)| {
                (*st == NodeRunStatus::Failed && !*active) || *st == NodeRunStatus::Cancelled
            });
            let min_one_ok = upstream_states
                .iter()
                .any(|(st, active)| edge_satisfied(*st, *active));
            Some(!any_failed && min_one_ok)
        }
        JoinRule::AnySuccess => {
            let any_ok = upstream_states
                .iter()
                .any(|(st, active)| edge_satisfied(*st, *active));
            Some(any_ok)
        }
    }
}

fn dfs_cycle<'a>(
    node: &'a str,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
    state: &mut BTreeMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
) -> Option<Vec<String>> {
    state.insert(node, 1);
    stack.push(node);
    if let Some(next_list) = adj.get(node) {
        for next in next_list {
            match state.get(next).copied().unwrap_or(0) {
                0 => {
                    if let Some(cycle) = dfs_cycle(next, adj, state, stack) {
                        return Some(cycle);
                    }
                }
                1 => {
                    let pos = stack.iter().position(|n| n == next).unwrap_or(0);
                    return Some(stack[pos..].iter().map(|s| (*s).to_string()).collect());
                }
                _ => {}
            }
        }
    }
    stack.pop();
    state.insert(node, 2);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::{NodeExecutionPolicy, NodeSpec, WorkflowMetadata};

    fn dummy_task(id: &str) -> NodeSpec {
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

    fn base_ir(nodes: Vec<NodeSpec>, finally_nodes: Vec<NodeSpec>) -> WorkflowIr {
        WorkflowIr {
            schema_version: "v1".to_string(),
            key: "demo".to_string(),
            name: "demo".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            requirements: vec![],
            defaults: BTreeMap::new(),
            sandbox: Default::default(),
            nodes,
            edges: vec![],
            finally_nodes,
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        }
    }

    #[test]
    fn linear_nodes_auto_derive_edges_and_validate() {
        let ir = base_ir(vec![dummy_task("a"), dummy_task("b")], vec![]);
        assert_eq!(resolve_effective_edges(&ir).len(), 1);
        assert!(validate_workflow_ir(&ir).is_ok());
        assert_eq!(compute_rework_reset_set(&ir, "a").len(), 2);
    }

    #[test]
    fn conditional_route_and_join_handles_on_failure_and_reworked() {
        let e1 = EdgeSpec {
            id: None,
            source: "a".to_string(),
            target: "b".to_string(),
            condition: EdgeCondition::RouteLabel {
                values: vec!["small".to_string()],
            },
        };
        let e2 = EdgeSpec {
            id: None,
            source: "a".to_string(),
            target: "c".to_string(),
            condition: EdgeCondition::Default,
        };
        let selected =
            select_outgoing_edges(&[&e1, &e2], true, &["small".to_string()], &BTreeMap::new());
        assert_eq!(selected, vec![0]);

        assert_eq!(
            evaluate_join_readiness(
                JoinRule::NoneFailedMinOneSuccess,
                &[
                    (NodeRunStatus::Succeeded, true),
                    (NodeRunStatus::Skipped, false),
                ],
            ),
            Some(true)
        );
        // 返工重置中的上游仍应等待
        assert_eq!(
            evaluate_join_readiness(JoinRule::AllSuccess, &[(NodeRunStatus::Reworked, false)]),
            None
        );
        // OnFailure/Always 激活的失败上游应触发后续处置节点
        assert_eq!(
            evaluate_join_readiness(JoinRule::AllSuccess, &[(NodeRunStatus::Failed, true)]),
            Some(true)
        );
        assert_eq!(
            evaluate_join_readiness(
                JoinRule::NoneFailedMinOneSuccess,
                &[
                    (NodeRunStatus::Failed, true),
                    (NodeRunStatus::Skipped, false)
                ],
            ),
            Some(true)
        );
    }

    #[test]
    fn reject_to_downstream_reserved_and_finally_collision_fail_validation() {
        let mut a = dummy_task("a");
        a.policy.reject_to = Some("b".to_string());
        let ir = base_ir(vec![a, dummy_task("b")], vec![]);
        assert!(matches!(
            validate_workflow_ir(&ir),
            Err(GraphValidationError::InvalidJumpTarget { .. })
        ));

        let reserved_ir = base_ir(vec![dummy_task("__manager__")], vec![]);
        assert!(matches!(
            validate_workflow_ir(&reserved_ir),
            Err(GraphValidationError::InvalidManagerConfig(_))
        ));

        let collide_ir = base_ir(vec![dummy_task("cleanup")], vec![dummy_task("cleanup")]);
        assert!(matches!(
            validate_workflow_ir(&collide_ir),
            Err(GraphValidationError::DuplicateNodeId(id)) if id == "cleanup"
        ));
    }
}
