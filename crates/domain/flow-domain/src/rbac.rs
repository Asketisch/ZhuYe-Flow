//! 双层 RBAC 权限模型（平台级 + 项目级）。

use serde::{Deserialize, Serialize};

/// 平台级全局角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformRole {
    PlatformAdmin,
    User,
}

/// 项目级成员角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    Viewer,
    Operator,
    Maintainer,
    Owner,
}

/// 需要鉴权的项目内操作动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RbacAction {
    ReadProject,
    TriggerAndOperateRun,
    DecideApproval,
    EditWorkflowAndCatalog,
    ManageProjectCredentials,
    ManageProjectMembers,
}

/// 判定平台角色与项目角色组合是否允许执行目标动作。
pub fn check_project_permission(
    platform_role: PlatformRole,
    project_role: Option<ProjectRole>,
    action: RbacAction,
) -> bool {
    if platform_role == PlatformRole::PlatformAdmin {
        return true;
    }
    let Some(role) = project_role else {
        return false;
    };
    match action {
        RbacAction::ReadProject => role >= ProjectRole::Viewer,
        RbacAction::TriggerAndOperateRun | RbacAction::DecideApproval => {
            role >= ProjectRole::Operator
        }
        RbacAction::EditWorkflowAndCatalog | RbacAction::ManageProjectCredentials => {
            role >= ProjectRole::Maintainer
        }
        RbacAction::ManageProjectMembers => role >= ProjectRole::Owner,
    }
}
