#![deny(warnings)]
//! 项目空间与成员 RBAC 管理接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{PlatformRole, RbacAction};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, parse_project_role, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize, Default)]
pub struct ListProjectsQuery {
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub discover: bool,
}

#[derive(Deserialize)]
pub struct CreateProjectReq {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Deserialize)]
pub struct UpsertMemberReq {
    pub user_id: Option<Uuid>,
    pub email: Option<String>,
    pub role: String,
}

pub async fn list_projects(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListProjectsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let is_admin = auth.platform_role == PlatformRole::PlatformAdmin;
    let items = state
        .storage
        .projects()
        .list_for_user_filtered(auth.user_id, is_admin, q.include_archived, q.discover)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateProjectReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if req.slug.trim().is_empty() || req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("slug 与 name 不能为空".to_string()));
    }
    let project = state
        .storage
        .projects()
        .create_project(
            req.slug.trim(),
            req.name.trim(),
            req.description.trim(),
            auth.user_id,
        )
        .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            Some(project.id),
            "project.created",
            "project",
            &project.id.to_string(),
            serde_json::json!({ "slug": project.slug }),
        )
        .await;
    Ok(Json(serde_json::json!(project)))
}

pub async fn get_project(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let project = state
        .storage
        .projects()
        .get_by_id(project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("项目不存在".to_string()))?;
    Ok(Json(serde_json::json!(project)))
}

pub async fn list_members(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let members = state.storage.projects().list_members(project_id).await?;
    Ok(Json(serde_json::json!({ "items": members })))
}

pub async fn upsert_member(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<UpsertMemberReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    if parse_project_role(&req.role).is_none() {
        return Err(ApiError::BadRequest(format!("非法项目角色: {}", req.role)));
    }
    let target_uid = if let Some(uid) = req.user_id {
        uid
    } else if let Some(email) = req.email {
        state
            .storage
            .users()
            .find_by_email(email.trim())
            .await?
            .ok_or_else(|| ApiError::NotFound("目标邮箱用户不存在".to_string()))?
            .id
    } else {
        return Err(ApiError::BadRequest(
            "必须提供 user_id 或 email".to_string(),
        ));
    };

    state
        .storage
        .projects()
        .upsert_member(project_id, target_uid, &req.role)
        .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            Some(project_id),
            "project.member_upserted",
            "user",
            &target_uid.to_string(),
            serde_json::json!({ "role": req.role }),
        )
        .await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn remove_member(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, user_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    let removed = state
        .storage
        .projects()
        .remove_member(project_id, user_id)
        .await?;
    Ok(Json(serde_json::json!({ "removed": removed })))
}

pub async fn list_platform_users(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "仅平台管理员可查看用户目录".to_string(),
        ));
    }
    let users = state.storage.users().list_users().await?;
    Ok(Json(serde_json::json!({ "items": users })))
}
