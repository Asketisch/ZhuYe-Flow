#![deny(warnings)]
//! 资产目录接口：Harness、Role、Skill 与 MCP Server（工作流编排见 workflows.rs）。

use axum::Json;
use axum::extract::{Query, State};
use flow_domain::{PlatformRole, RbacAction};
use flow_protocol::{AgentRoleSpec, McpServerSpec, SkillSpec};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

pub use flow_protocol::{SUPPORTED_HARNESSES, supported_harness_keys as available_harness_keys};

#[derive(Deserialize)]
pub struct ProjectScopeQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct SaveRoleReq {
    pub project_id: Option<Uuid>,
    pub spec: AgentRoleSpec,
}

#[derive(Deserialize)]
pub struct SaveSkillReq {
    pub project_id: Option<Uuid>,
    pub spec: SkillSpec,
}

#[derive(Deserialize)]
pub struct SaveMcpReq {
    pub project_id: Option<Uuid>,
    pub spec: McpServerSpec,
}

pub async fn list_harnesses(_auth: AuthUser) -> Json<serde_json::Value> {
    let items: Vec<_> = SUPPORTED_HARNESSES
        .iter()
        .map(|(id, name, in_proc)| {
            serde_json::json!({
                "id": id,
                "display_name": name,
                "in_process": in_proc,
            })
        })
        .collect();
    Json(serde_json::json!({ "items": items }))
}

pub async fn list_roles(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_roles(q.project_id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_role(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveRoleReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局角色".to_string()));
        }
        None => {}
    }
    let row = state
        .storage
        .catalog()
        .upsert_role(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn list_skills(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_skills(q.project_id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_skill(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveSkillReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局技能".to_string()));
        }
        None => {}
    }
    let row = state
        .storage
        .catalog()
        .upsert_skill(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn list_mcps(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_mcps(q.project_id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_mcp(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveMcpReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局 MCP".to_string()));
        }
        None => {}
    }
    let row = state
        .storage
        .catalog()
        .upsert_mcp(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

// 工作流编排域独立成模块；以下 re-export 保持既有引用路径稳定。
pub use super::workflows::{
    CloneWorkflowReq, SaveWorkflowReq, SetWorkflowEndpointReq, ValidateWorkflowReq,
    resolve_workflow_input,
};
