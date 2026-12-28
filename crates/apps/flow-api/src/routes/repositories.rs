//! 项目 Git 代码仓库注册表管理与连通性验证接口。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{
    RbacAction, allow_private_http_from_env, derive_repo_name, normalize_work_branch_prefix,
    validate_branch_name, validate_outbound_url_static, validate_repo_url_with_policy,
};
use flow_protocol::RepositorySpec;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::workspace::dispatch_workspace_op;

#[derive(Deserialize)]
pub struct UpsertRepositoryReq {
    pub id: Option<Uuid>,
    pub name: Option<String>,
    pub repo_url: String,
    pub default_branch: Option<String>,
    pub work_branch_prefix: Option<String>,
    pub credential_id: Option<Uuid>,
    pub local_path: Option<String>,
}

pub async fn list_repositories(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .repositories()
        .list_for_project(project_id)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_repository(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<UpsertRepositoryReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let is_admin = crate::authz::require_platform_admin(&auth).is_ok();
    // 若指定已有仓库 ID，校验其必须归属当前项目，防止跨项目覆盖。
    if let Some(existing_id) = req.id
        && let Some(existing) = state.storage.repositories().get_by_id(existing_id).await?
        && existing.project_id != project_id
    {
        return Err(ApiError::Forbidden(
            "禁止跨项目修改代码仓库配置".to_string(),
        ));
    }
    let repo_url =
        validate_repo_url_with_policy(&req.repo_url, is_admin).map_err(ApiError::BadRequest)?;
    if !is_admin && (repo_url.starts_with("http://") || repo_url.starts_with("https://")) {
        validate_outbound_url_static(&repo_url, allow_private_http_from_env())
            .map_err(ApiError::BadRequest)?;
    }
    let mut local_path = req
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if local_path.is_some() && !is_admin {
        return Err(ApiError::Forbidden(
            "仅平台管理员可绑定宿主机本地仓库路径".to_string(),
        ));
    }
    // 修复原因/依据：管理员在 repo_url 填入本地路径或 file:// 时，执行面（workspace_ops/git_prep）
    // 仅以 local_path 非空判定 allow_local=true；同步写入 local_path 可在不放松执行面守卫的前提下
    // 修复 S2 管理员注册本地测试仓库后 verify 返回 400 的回归。
    if local_path.is_none()
        && is_admin
        && (repo_url.starts_with('/') || repo_url.starts_with("file://"))
    {
        local_path = Some(repo_url.clone());
    }
    let default_branch = validate_branch_name(
        req.default_branch
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("main"),
    )
    .map_err(ApiError::BadRequest)?;
    let prefix = normalize_work_branch_prefix(req.work_branch_prefix.as_deref().unwrap_or("flow/"))
        .map_err(ApiError::BadRequest)?;
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| derive_repo_name(&repo_url), ToString::to_string);

    if let Some(cid) = req.credential_id {
        let cred = state
            .storage
            .credentials()
            .get_summary(cid)
            .await?
            .ok_or_else(|| ApiError::BadRequest("关联的凭据不存在".to_string()))?;
        // 校验凭据归属：仅允许平台共享、本项目或当前用户个人凭据，防止跨租户盗用他人凭据 ID。
        let allowed = match cred.scope.as_str() {
            "platform_shared" => true,
            "project_shared" => cred.project_id == Some(project_id),
            "user_personal" => cred.owner_user_id == Some(auth.user_id),
            _ => false,
        };
        if !allowed {
            return Err(ApiError::Forbidden(
                "无权引用该凭据：仅可使用平台共享、本项目或本人个人凭据".to_string(),
            ));
        }
    }

    let spec = RepositorySpec {
        id: req.id,
        project_id,
        name,
        repo_url,
        default_branch,
        work_branch_prefix: prefix,
        credential_id: req.credential_id,
        local_path,
    };
    let row = state.storage.repositories().upsert(&spec).await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            Some(project_id),
            "repository.upserted",
            "repository",
            &row.id.to_string(),
            serde_json::json!({ "name": row.name, "default_branch": row.default_branch }),
        )
        .await;
    Ok(Json(serde_json::json!(row)))
}

pub async fn get_repository(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = state
        .storage
        .repositories()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("代码仓库不存在".to_string()))?;
    require_project_permission(&state, &auth, row.project_id, RbacAction::ReadProject).await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn delete_repository(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = state
        .storage
        .repositories()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("代码仓库不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        row.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    state.storage.repositories().delete(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn verify_repository(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = state
        .storage
        .repositories()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("代码仓库不存在".to_string()))?;
    require_project_permission(&state, &auth, row.project_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "repository",
        id,
        "verify",
        serde_json::json!({}),
        Some(auth.user_id),
        25,
    )
    .await?;
    Ok(Json(val))
}
