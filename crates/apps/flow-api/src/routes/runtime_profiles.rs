#![deny(warnings)]
//! Agent 节点运行时环境配置 CRUD API（`/api/v1/runtime-profiles`）。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use flow_protocol::AgentRuntimeProfileSpec;
use flow_storage::AgentRuntimeProfileRow;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct SaveProfileReq {
    pub project_id: Option<Uuid>,
    pub spec: AgentRuntimeProfileSpec,
}

/// 列出当前用户可见的运行时环境模板（项目私有 + 平台共享）。
pub async fn list_runtime_profiles(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items: Vec<AgentRuntimeProfileRow> = state
        .storage
        .runtime_profiles()
        .list_visible(q.project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

/// 创建或按 `(project_id, key)` 幂等更新运行时环境模板。
pub async fn save_runtime_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveProfileReq>,
) -> Result<Json<AgentRuntimeProfileRow>, ApiError> {
    if req.spec.key.trim().is_empty() || req.spec.name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "运行时配置 key 与 name 不能为空".into(),
        ));
    }
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let row = state
        .storage
        .runtime_profiles()
        .upsert(req.project_id, &req.spec, false, Some(auth.user_id))
        .await?;
    Ok(Json(row))
}

/// 按 ID 更新已有运行时环境模板。
pub async fn update_runtime_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SaveProfileReq>,
) -> Result<Json<AgentRuntimeProfileRow>, ApiError> {
    let existing = state
        .storage
        .runtime_profiles()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("运行时环境配置不存在".into()))?;
    if let Some(pid) = existing.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let row = state
        .storage
        .runtime_profiles()
        .update_by_id(id, &req.spec)
        .await?
        .ok_or_else(|| ApiError::NotFound("运行时环境配置不存在".into()))?;
    Ok(Json(row))
}

/// 按 ID 删除运行时环境模板。
pub async fn delete_runtime_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let existing = state
        .storage
        .runtime_profiles()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("运行时环境配置不存在".into()))?;
    if let Some(pid) = existing.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let deleted = state.storage.runtime_profiles().delete_by_id(id).await?;
    Ok(Json(json!({ "deleted": deleted })))
}
