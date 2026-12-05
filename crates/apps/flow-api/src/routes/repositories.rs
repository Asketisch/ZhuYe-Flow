//! 项目 Git 代码仓库注册表管理与连通性验证接口。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{
    RbacAction, derive_repo_name, normalize_work_branch_prefix, validate_branch_name,
    validate_repo_url,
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
    let repo_url = validate_repo_url(&req.repo_url).map_err(ApiError::BadRequest)?;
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

    if let Some(cid) = req.credential_id
        && state
            .storage
            .credentials()
            .get_summary(cid)
            .await?
            .is_none()
    {
        return Err(ApiError::BadRequest("关联的凭据不存在".to_string()));
    }

    let spec = RepositorySpec {
        id: req.id,
        project_id,
        name,
        repo_url,
        default_branch,
        work_branch_prefix: prefix,
        credential_id: req.credential_id,
        local_path: req
            .local_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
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
