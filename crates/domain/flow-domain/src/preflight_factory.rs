//! 工作流工厂规范预检（从 `preflight.rs` 拆分以维持单文件行数上限）。
//!
//! 检查三类低侵入工程护栏（仅发 `warning` / `info`，不阻断小型演示流程）：
//! 1. 构建与验证/评审角色未分离（同一角色既实现又自审）；
//! 2. 含 Agent 实现节点但缺乏任何验证门禁或证据产物；
//! 3. 可并行化的无数据依赖相邻节点建议。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{NodeKind, NodeSpec, PreflightIssue, WorkflowIr};

fn is_verifier_like(node: &NodeSpec) -> bool {
    let id = node.id.to_ascii_lowercase();
    let title = node.title.to_ascii_lowercase();
    [
        "review", "verify", "verifier", "audit", "gate", "qa", "test",
    ]
    .iter()
    .any(|kw| id.contains(kw) || title.contains(kw))
}

fn node_references_id(node: &NodeSpec, target_id: &str) -> bool {
    let needle_nodes = format!("nodes.{target_id}");
    let serialized = serde_json::to_string(node).unwrap_or_default();
    serialized.contains(&needle_nodes)
}

/// 在全量预检末尾追加角色分离、运行验证门禁与并行化建议。
pub fn check_factory_invariants(ir: &WorkflowIr, issues: &mut Vec<PreflightIssue>) {
    let enabled_nodes: Vec<&NodeSpec> = ir.nodes.iter().filter(|n| n.enabled).collect();
    if enabled_nodes.is_empty() {
        return;
    }

    let by_id: BTreeMap<&str, &NodeSpec> =
        enabled_nodes.iter().map(|n| (n.id.as_str(), *n)).collect();

    let mut inbound: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut outbound: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &ir.edges {
        if by_id.contains_key(edge.source.as_str()) && by_id.contains_key(edge.target.as_str()) {
            inbound
                .entry(edge.target.as_str())
                .or_default()
                .push(edge.source.as_str());
            outbound
                .entry(edge.source.as_str())
                .or_default()
                .push(edge.target.as_str());
        }
    }

    // 1. 验证/评审节点与上游构建节点是否复用同一 role_ref
    for node in &enabled_nodes {
        if !is_verifier_like(node) {
            continue;
        }
        let NodeKind::Agent {
            role_ref: Some(verifier_role),
            ..
        } = &node.kind
        else {
            continue;
        };
        let Some(preds) = inbound.get(node.id.as_str()) else {
            continue;
        };
        for pred_id in preds {
            let Some(pred) = by_id.get(pred_id) else {
                continue;
            };
            if is_verifier_like(pred) {
                continue;
            }
            if let NodeKind::Agent {
                role_ref: Some(author_role),
                ..
            } = &pred.kind
                && author_role == verifier_role
            {
                issues.push(PreflightIssue::detailed(
                    "warning",
                    verifier_role,
                    Some(node.id.clone()),
                    "verifier_same_role",
                    Some("role_ref"),
                    format!(
                        "验证/评审节点 '{}' 与上游节点 '{}' 共用角色 '{}'，建议拆分独立验证角色以避免自审盲区",
                        node.id, pred.id, verifier_role
                    ),
                ));
            }
        }
    }

    // 2. 含 Agent 节点但缺乏任何验证门禁/人工审批/运行证据输出
    let has_agent = enabled_nodes
        .iter()
        .any(|n| matches!(n.kind, NodeKind::Agent { .. }));
    if has_agent {
        let has_verification = enabled_nodes.iter().any(|n| match &n.kind {
            NodeKind::Agent { verification, .. } => !verification.is_empty(),
            NodeKind::Approval { .. } => true,
            NodeKind::Task { .. } => is_verifier_like(n),
            _ => false,
        });
        if !has_verification {
            issues.push(PreflightIssue::detailed(
                "warning",
                &ir.key,
                None,
                "missing_verification_gate",
                Some("nodes"),
                "工作流包含 Agent 节点但未配置 verification 门禁、测试 Task 或人工审批节点，建议补充运行验证证据再放行",
            ));
        }
    }

    // 3. 串联相邻节点间若无显式变量引用依赖，则提示可扇出并行
    let mut hinted = BTreeSet::new();
    for edge in &ir.edges {
        if hinted.len() >= 3 {
            break;
        }
        let (Some(src), Some(dst)) = (
            by_id.get(edge.source.as_str()),
            by_id.get(edge.target.as_str()),
        ) else {
            continue;
        };
        if !matches!(src.kind, NodeKind::Agent { .. })
            || !matches!(dst.kind, NodeKind::Agent { .. })
        {
            continue;
        }
        if is_verifier_like(dst) {
            continue;
        }
        let src_out_deg = outbound.get(src.id.as_str()).map_or(0, Vec::len);
        let dst_in_deg = inbound.get(dst.id.as_str()).map_or(0, Vec::len);
        if src_out_deg == 1
            && dst_in_deg == 1
            && !node_references_id(dst, &src.id)
            && src.artifact_outputs.is_empty()
            && hinted.insert(format!("{}->{}", src.id, dst.id))
        {
            issues.push(PreflightIssue::detailed(
                "info",
                &dst.id,
                Some(dst.id.clone()),
                "parallelizable_chain",
                Some("edges"),
                format!(
                    "串联节点 '{}' -> '{}' 未检测到显式输出引用或产物依赖，如相互独立可考虑扇出并行以缩短关键路径",
                    src.id, dst.id
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use flow_protocol::{EdgeCondition, EdgeSpec, JoinRule, SandboxSpec, WorkflowMetadata};

    use super::*;

    fn agent_node(id: &str, title: &str, role: &str) -> NodeSpec {
        NodeSpec {
            id: id.to_string(),
            title: title.to_string(),
            kind: NodeKind::Agent {
                role_ref: Some(role.to_string()),
                harness: Some("mock".to_string()),
                model: None,
                effort: None,
                node_prompt: Some("run".to_string()),
                verification: Vec::new(),
                self_loop: None,
                toolhub_tools: Vec::new(),
                capability_policy: None,
                subflow_policy: None,
                runtime_override: Default::default(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: Vec::new(),
            join_rule: JoinRule::AllSuccess,
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        }
    }

    fn base_ir(nodes: Vec<NodeSpec>, edges: Vec<EdgeSpec>) -> WorkflowIr {
        WorkflowIr {
            schema_version: "v1".to_string(),
            key: "factory-check".to_string(),
            name: "Factory Check".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            defaults: BTreeMap::new(),
            sandbox: SandboxSpec::default(),
            manager: None,
            nodes,
            edges,
            finally_nodes: Vec::new(),
            capability_policy: None,
            subflow_policy: None,
            requirements: Default::default(),
        }
    }

    #[test]
    fn warns_when_verifier_reuses_author_role() {
        let ir = base_ir(
            vec![
                agent_node("build", "实现功能", "coder"),
                agent_node("review", "代码审查", "coder"),
            ],
            vec![EdgeSpec {
                id: Some("e1".to_string()),
                source: "build".to_string(),
                target: "review".to_string(),
                condition: EdgeCondition::OnSuccess,
            }],
        );
        let mut issues = Vec::new();
        check_factory_invariants(&ir, &mut issues);
        assert!(
            issues
                .iter()
                .any(|i| i.code.as_deref() == Some("verifier_same_role"))
        );
        assert!(
            issues
                .iter()
                .any(|i| i.code.as_deref() == Some("missing_verification_gate"))
        );
    }

    #[test]
    fn passes_role_separation_and_detects_parallel_hint() {
        let build = agent_node("build_a", "模块 A", "coder");
        let review = agent_node("review", "独立验收", "reviewer");
        let build_b = agent_node("build_b", "模块 B", "coder_b");
        let gate_task = NodeSpec {
            id: "test_gate".to_string(),
            title: "Test Gate".to_string(),
            kind: NodeKind::Task {
                executor: "shell".to_string(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: Vec::new(),
            join_rule: JoinRule::AllSuccess,
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        };
        let ir = base_ir(
            vec![build, build_b, review, gate_task],
            vec![
                EdgeSpec {
                    id: Some("e1".to_string()),
                    source: "build_a".to_string(),
                    target: "build_b".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: Some("e2".to_string()),
                    source: "build_b".to_string(),
                    target: "review".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: Some("e3".to_string()),
                    source: "review".to_string(),
                    target: "test_gate".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
            ],
        );
        let mut issues = Vec::new();
        check_factory_invariants(&ir, &mut issues);
        assert!(
            !issues
                .iter()
                .any(|i| i.code.as_deref() == Some("verifier_same_role"))
        );
        assert!(
            !issues
                .iter()
                .any(|i| i.code.as_deref() == Some("missing_verification_gate"))
        );
        assert!(
            issues
                .iter()
                .any(|i| i.code.as_deref() == Some("parallelizable_chain"))
        );
    }
}
