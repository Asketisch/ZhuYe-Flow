//! 审批停滞原因解释与处理人收窄判定（纯领域规则，零 IO）。

use flow_protocol::{EdgeCondition, NodeKind, WorkflowIr};
use serde_json::Value;
use uuid::Uuid;

use crate::rbac::ProjectRole;

/// 审批关口的流转解释结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalWaitExplanation {
    pub node_title: String,
    pub upstream_nodes: Vec<String>,
    pub next_on_approve: Vec<String>,
    pub next_on_reject: Option<String>,
    pub wait_reason: String,
}

/// 根据工作流拓扑与节点定义生成“为何停在这里、通过/驳回各自去哪”的清晰解释文案。
pub fn build_approval_wait_reason(
    ir: &WorkflowIr,
    node_id: &str,
    interaction_phase: &str,
    explicit_reject_to: Option<&str>,
    turns_exhausted: bool,
) -> ApprovalWaitExplanation {
    let edges = crate::graph::resolve_effective_edges(ir);
    let node_opt = ir.nodes.iter().find(|n| n.id == node_id);
    let node_title = node_opt.map_or_else(
        || node_id.to_string(),
        |n| {
            if n.title.trim().is_empty() {
                n.id.clone()
            } else {
                n.title.clone()
            }
        },
    );

    let title_of = |id: &str| {
        ir.nodes.iter().find(|n| n.id == id).map_or_else(
            || format!("#{id}"),
            |n| {
                if n.title.trim().is_empty() {
                    n.id.clone()
                } else {
                    format!("{} (#{})", n.title, n.id)
                }
            },
        )
    };

    let mut upstream_nodes = Vec::new();
    let mut next_on_approve = Vec::new();
    for e in &edges {
        if e.target == node_id && !upstream_nodes.contains(&e.source) {
            upstream_nodes.push(e.source.clone());
        }
        if e.source == node_id
            && matches!(
                e.condition,
                EdgeCondition::Always
                    | EdgeCondition::OnSuccess
                    | EdgeCondition::Default
                    | EdgeCondition::RouteLabel { .. }
                    | EdgeCondition::ArtifactPointer { .. }
            )
            && !next_on_approve.contains(&e.target)
        {
            next_on_approve.push(e.target.clone());
        }
    }

    let next_on_reject = explicit_reject_to
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            node_opt.and_then(|n| match &n.kind {
                NodeKind::Approval { reject_to, .. } => reject_to.clone(),
                _ => n.policy.reject_to.clone(),
            })
        });

    let mut parts = Vec::new();
    if turns_exhausted {
        parts.push(format!(
            "节点「{node_title}」自纠错轮次已耗尽，等待人工裁决"
        ));
    } else if !upstream_nodes.is_empty() {
        let up_text = upstream_nodes
            .iter()
            .map(|id| title_of(id))
            .collect::<Vec<_>>()
            .join("、");
        let phase_label = match interaction_phase {
            "before" => "执行前确认",
            "after" => "执行后验收",
            _ => "人工关口确认",
        };
        parts.push(format!(
            "上游 {up_text} 已就绪，当前停在「{node_title}」{phase_label}"
        ));
    } else {
        parts.push(format!("当前停在「{node_title}」等待人工处理"));
    }

    if !next_on_approve.is_empty() {
        let next_text = next_on_approve
            .iter()
            .map(|id| title_of(id))
            .collect::<Vec<_>>()
            .join("、");
        parts.push(format!("通过后推进至 {next_text}"));
    } else {
        parts.push("通过后进入流程收尾".to_string());
    }

    if let Some(rej) = next_on_reject.as_deref() {
        parts.push(format!("驳回将回退至 {}", title_of(rej)));
    } else {
        parts.push("未配置回退目标，忽略可优雅跳过当前节点".to_string());
    }

    ApprovalWaitExplanation {
        node_title,
        upstream_nodes,
        next_on_approve,
        next_on_reject,
        wait_reason: parts.join("；"),
    }
}

/// 校验当前操作者是否落在审批记录指定的 `assignees` 范围内。
///
/// 安全与防锁死原则：平台管理员与项目 `Owner` 始终具备兜底裁决权；
/// 当 `users` 和 `roles` 均为空时，允许所有具备 `DecideApproval` 权限的成员处理。
pub fn approval_allows_actor(
    assignees: &Value,
    user_id: Uuid,
    project_role: Option<ProjectRole>,
    is_platform_admin: bool,
) -> bool {
    if is_platform_admin || project_role == Some(ProjectRole::Owner) {
        return true;
    }
    let mut invalid_users = false;
    let mut users: Vec<Uuid> = Vec::new();
    if let Some(raw_users) = assignees.get("users") {
        let Some(arr) = raw_users.as_array() else {
            return false;
        };
        for item in arr {
            if let Some(uid) = item.as_str().and_then(|s| Uuid::parse_str(s.trim()).ok()) {
                users.push(uid);
            } else {
                invalid_users = true;
            }
        }
    }
    let mut invalid_roles = false;
    let mut roles: Vec<String> = Vec::new();
    if let Some(raw_roles) = assignees.get("roles") {
        let Some(arr) = raw_roles.as_array() else {
            return false;
        };
        for item in arr {
            if let Some(r) = item
                .as_str()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
                roles.push(r);
            } else {
                invalid_roles = true;
            }
        }
    }

    // 修复原因：当 assignees 显式配置了用户或角色但存在非法条目时必须 fail-closed，
    // 防止 filter_map 吞掉脏数据后落入空列表分支把审批权放开给所有成员。
    if users.is_empty() && roles.is_empty() {
        return !(invalid_users || invalid_roles);
    }
    if users.contains(&user_id) {
        return true;
    }
    if let Some(role) = project_role {
        let role_key = match role {
            ProjectRole::Owner => "owner",
            ProjectRole::Maintainer => "maintainer",
            ProjectRole::Operator => "operator",
            ProjectRole::Viewer => "viewer",
        };
        if roles.iter().any(|r| r == role_key) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use flow_protocol::{EdgeSpec, NodeSpec, SandboxSpec, WorkflowMetadata};
    use serde_json::json;

    use super::*;

    fn mk_node(id: &str, title: &str, reject_to: Option<&str>) -> NodeSpec {
        NodeSpec {
            id: id.to_string(),
            title: title.to_string(),
            kind: NodeKind::Approval {
                prompt: "check".to_string(),
                assignee_roles: vec![],
                assignee_users: vec![],
                reject_to: reject_to.map(ToString::to_string),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        }
    }

    #[test]
    fn wait_reason_includes_upstream_next_and_reject_target() {
        let ir = WorkflowIr {
            schema_version: "v1".to_string(),
            key: "demo".to_string(),
            name: "Demo".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            requirements: vec![],
            defaults: BTreeMap::new(),
            sandbox: SandboxSpec::default(),
            nodes: vec![
                mk_node("dev", "编码实现", None),
                mk_node("gate", "上线审批", Some("dev")),
                mk_node("deploy", "发布", None),
            ],
            edges: vec![
                EdgeSpec {
                    id: None,
                    source: "dev".to_string(),
                    target: "gate".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: None,
                    source: "gate".to_string(),
                    target: "deploy".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
            ],
            finally_nodes: vec![],
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        };

        let exp = build_approval_wait_reason(&ir, "gate", "during", None, false);
        assert_eq!(exp.upstream_nodes, vec!["dev"]);
        assert_eq!(exp.next_on_approve, vec!["deploy"]);
        assert_eq!(exp.next_on_reject.as_deref(), Some("dev"));
        assert!(exp.wait_reason.contains("编码实现"));
        assert!(exp.wait_reason.contains("发布"));
        assert!(exp.wait_reason.contains("驳回将回退至"));
    }

    #[test]
    fn assignees_filter_enforces_roles_and_users_with_owner_fallback() {
        let uid_a = Uuid::new_v4();
        let uid_b = Uuid::new_v4();
        let assignees = json!({ "roles": ["maintainer"], "users": [uid_a.to_string()] });
        assert!(approval_allows_actor(
            &assignees,
            uid_a,
            Some(ProjectRole::Operator),
            false
        ));
        assert!(!approval_allows_actor(
            &assignees,
            uid_b,
            Some(ProjectRole::Operator),
            false
        ));
        assert!(approval_allows_actor(
            &assignees,
            uid_b,
            Some(ProjectRole::Maintainer),
            false
        ));
        assert!(approval_allows_actor(
            &assignees,
            uid_b,
            Some(ProjectRole::Owner),
            false
        ));
        assert!(approval_allows_actor(&assignees, uid_b, None, true));
    }
}
