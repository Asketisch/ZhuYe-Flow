#![deny(warnings)]
//! 项目空间与成员 RBAC 管理接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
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
    let is_admin = crate::authz::require_platform_admin(&auth).is_ok();
    let discover = q.discover && auth.token_project_id.is_none();
    let mut items = state
        .storage
        .projects()
        .list_for_user_filtered(auth.user_id, is_admin, q.include_archived, discover)
        .await?;
    if let Some(bound_pid) = auth.token_project_id {
        items.retain(|p| p.id == bound_pid);
    }
    // 发现模式下对非成员项目剥离敏感 settings，避免跨项目泄露自定义配置。
    if discover && !is_admin {
        let mine: std::collections::HashSet<Uuid> = state
            .storage
            .projects()
            .list_for_user(auth.user_id, false)
            .await?
            .into_iter()
            .map(|p| p.id)
            .collect();
        for p in &mut items {
            if !mine.contains(&p.id) {
                p.settings = serde_json::json!({});
            }
        }
    }
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateProjectReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if auth.token_project_id.is_some() {
        return Err(ApiError::Forbidden(
            "项目限定 Token 不允许创建新项目".to_string(),
        ));
    }
    if let Some(scopes) = &auth.token_scopes
        && !flow_domain::pat_scope_allows(Some(scopes.as_slice()), "admin")
    {
        return Err(ApiError::Forbidden(
            "当前 PAT 缺少创建项目所需的 admin 权限范围".to_string(),
        ));
    }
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
    crate::authz::require_platform_admin(&auth)?;
    let users = state.storage.users().list_users().await?;
    Ok(Json(serde_json::json!({ "items": users })))
}
