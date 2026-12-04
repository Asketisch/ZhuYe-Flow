//! 工作流启动前预检（Preflight）：在创建 Run 之前发现缺失角色、Harness 或凭据。

use std::collections::BTreeSet;

use flow_protocol::{NodeKind, PreflightIssue, PreflightReport, WorkflowIr};

/// 执行工作流启动前预检。
pub fn run_preflight(
    ir: &WorkflowIr,
    available_roles: &BTreeSet<String>,
    available_harnesses: &BTreeSet<String>,
    available_credentials: &BTreeSet<String>,
) -> PreflightReport {
    let mut issues = Vec::new();

    for req in &ir.requirements {
        if !available_credentials.contains(&req.key) {
            issues.push(PreflightIssue {
                severity: "error".to_string(),
                key: req.key.clone(),
                node_id: req.node_id.clone(),
                message: format!("缺少必要凭据或依赖 '{}': {}", req.label, req.key),
            });
        }
    }

    for node in &ir.nodes {
        if !node.enabled {
            continue;
        }
        if let NodeKind::Agent {
            role_ref, harness, ..
        } = &node.kind
        {
            if let Some(role) = role_ref
                && !available_roles.contains(role)
            {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: role.clone(),
                    node_id: Some(node.id.clone()),
                    message: format!("节点 '{}' 引用的角色 '{}' 不存在", node.id, role),
                });
            }
            if let Some(h) = harness
                && !available_harnesses.contains(h)
            {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: h.clone(),
                    node_id: Some(node.id.clone()),
                    message: format!("节点 '{}' 指定的 Harness '{}' 未注册", node.id, h),
                });
            }
        }
    }

    let has_error = issues.iter().any(|i| i.severity == "error");
    PreflightReport {
        ready: !has_error,
        issues,
    }
}
