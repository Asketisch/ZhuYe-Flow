//! 跨项目外键归属校验助手（统一防止路线图与协作接口产生跨租户 IDOR 引用）。

use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

/// 确认目标 Issue 存在且归属 `project_id`。
pub(crate) async fn ensure_issue_in_project(
    state: &AppState,
    project_id: Uuid,
    issue_id: Uuid,
) -> Result<(), ApiError> {
    let row = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联需求不存在".to_string()))?;
    if row.project_id != project_id {
        return Err(ApiError::Forbidden("禁止跨项目引用需求".to_string()));
    }
    Ok(())
}

/// 确认目标 Run 存在且归属 `project_id`。
pub(crate) async fn ensure_run_in_project(
    state: &AppState,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<(), ApiError> {
    let row = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联运行记录不存在".to_string()))?;
    if row.project_id != Some(project_id) {
        return Err(ApiError::Forbidden("禁止跨项目引用运行记录".to_string()));
    }
    Ok(())
}

/// 确认目标工作流存在且归属 `project_id`（或为平台级公共工作流 `project_id = None`）。
pub(crate) async fn ensure_workflow_visible_in_project(
    state: &AppState,
    project_id: Uuid,
    workflow_id: Uuid,
) -> Result<(), ApiError> {
    let row = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联工作流不存在".to_string()))?;
    if let Some(wf_pid) = row.project_id
        && wf_pid != project_id
    {
        return Err(ApiError::Forbidden("禁止跨项目引用工作流".to_string()));
    }
    Ok(())
}

/// 确认目标代码仓库存在且归属 `project_id`。
pub(crate) async fn ensure_repo_in_project(
    state: &AppState,
    project_id: Uuid,
    repo_id: Uuid,
) -> Result<(), ApiError> {
    let row = state
        .storage
        .repositories()
        .get_by_id(repo_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联代码仓库不存在".to_string()))?;
    if row.project_id != project_id {
        return Err(ApiError::Forbidden("禁止跨项目引用代码仓库".to_string()));
    }
    Ok(())
}

/// 确认目标沙盒存在且归属 `project_id`。
pub(crate) async fn ensure_sandbox_in_project(
    state: &AppState,
    project_id: Uuid,
    sandbox_id: Uuid,
) -> Result<(), ApiError> {
    let row = state
        .storage
        .sandboxes()
        .get_by_id(sandbox_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联沙盒不存在".to_string()))?;
    if row.project_id != Some(project_id) {
        return Err(ApiError::Forbidden("禁止跨项目引用或锁定沙盒".to_string()));
    }
    Ok(())
}

/// 确认目标角色存在且归属 `project_id`（或为平台级公共角色 `project_id = None`）。
pub(crate) async fn ensure_role_visible_in_project(
    state: &AppState,
    project_id: Uuid,
    role_id: Uuid,
) -> Result<(), ApiError> {
    let roles = state.storage.catalog().list_roles(Some(project_id)).await?;
    if roles.iter().any(|r| r.id == role_id) {
        return Ok(());
    }
    let globals = state.storage.catalog().list_roles(None).await?;
    if globals
        .iter()
        .any(|r| r.id == role_id && r.project_id.is_none())
    {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "关联角色不存在或不属于该项目".to_string(),
    ))
}

/// 确认目标用户为该项目成员。
pub(crate) async fn ensure_member_in_project(
    state: &AppState,
    project_id: Uuid,
    user_id: Uuid,
) -> Result<(), ApiError> {
    let role = state
        .storage
        .projects()
        .get_member_role(project_id, user_id)
        .await?;
    if role.is_none() {
        return Err(ApiError::Forbidden("目标用户不是该项目成员".to_string()));
    }
    Ok(())
}

/// 确认父评论存在且归属指定 Issue。
pub(crate) async fn ensure_comment_in_issue(
    state: &AppState,
    issue_id: Uuid,
    comment_id: Uuid,
) -> Result<(), ApiError> {
    let comment = state
        .storage
        .issues()
        .get_comment_by_id(comment_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("父评论不存在".to_string()))?;
    if comment.issue_id != issue_id {
        return Err(ApiError::Forbidden("禁止跨需求引用父评论".to_string()));
    }
    Ok(())
}
