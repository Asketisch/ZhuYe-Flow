#![deny(warnings)]
//! 业务域治理、项目软归档恢复与入组申请审批接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::{require_jwt_session, require_platform_admin};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CreateDomainReq {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub owner_user_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct AssignDomainReq {
    pub business_domain_id: Option<Uuid>,
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize)]
pub struct ReportQuery {
    pub days: Option<i32>,
}

#[derive(Deserialize)]
pub struct CreateJoinRequestReq {
    pub requested_role: Option<String>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Deserialize)]
pub struct DecideJoinReq {
    #[serde(default)]
    pub note: String,
}

pub async fn list_business_domains(
    State(state): State<AppState>,
    _auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let items = state.storage.governance().list_business_domains().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_business_domain(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateDomainReq>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    if req.slug.trim().is_empty() || req.name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "业务域 slug 与名称不能为空".to_string(),
        ));
    }
    let row = state
        .storage
        .governance()
        .create_business_domain(
            req.slug.trim(),
            req.name.trim(),
            req.description.trim(),
            req.owner_user_id,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_business_domain(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    let ok = state
        .storage
        .governance()
        .delete_business_domain(id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("业务域不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn assign_project_domain(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<AssignDomainReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    state
        .storage
        .governance()
        .assign_project_domain(
            project_id,
            req.business_domain_id,
            auth.user_id,
            req.note.trim(),
        )
        .await?;
    Ok(Json(
        json!({ "assigned": true, "project_id": project_id, "business_domain_id": req.business_domain_id }),
    ))
}

pub async fn list_project_domain_assignments(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .governance()
        .list_domain_assignments(project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn get_business_domain_report(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ReportQuery>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let items = state.storage.analytics().domain_report(days).await?;
    let delivery = state
        .storage
        .analytics()
        .delivery_metrics(None, days)
        .await?;
    Ok(Json(
        json!({ "days": days, "items": items, "delivery": delivery }),
    ))
}

pub async fn archive_project(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    let ok = state
        .storage
        .governance()
        .set_project_archived(project_id, true)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("项目不存在".to_string()));
    }
    Ok(Json(json!({ "archived": true, "project_id": project_id })))
}

pub async fn restore_project(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    let ok = state
        .storage
        .governance()
        .set_project_archived(project_id, false)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("项目不存在".to_string()));
    }
    Ok(Json(json!({ "restored": true, "project_id": project_id })))
}

pub async fn list_join_requests(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ManageProjectMembers).await?;
    let items = state
        .storage
        .governance()
        .list_join_requests(project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_join_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateJoinRequestReq>,
) -> Result<Json<Value>, ApiError> {
    require_jwt_session(&auth)?;
    let role = req.requested_role.as_deref().unwrap_or("operator");
    if !matches!(role, "maintainer" | "operator" | "viewer") {
        return Err(ApiError::BadRequest(
            "requested_role 仅支持 maintainer/operator/viewer".to_string(),
        ));
    }
    let row = state
        .storage
        .governance()
        .create_join_request(project_id, auth.user_id, role, req.reason.trim())
        .await?;
    Ok(Json(json!(row)))
}

async fn authorize_join_decision(
    state: &AppState,
    auth: &AuthUser,
    request_id: Uuid,
) -> Result<(), ApiError> {
    let join_req = state
        .storage
        .governance()
        .get_join_request_by_id(request_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("入组申请不存在".to_string()))?;
    require_project_permission(
        state,
        auth,
        join_req.project_id,
        RbacAction::ManageProjectMembers,
    )
    .await?;
    if join_req.requester_user_id == auth.user_id && require_platform_admin(auth).is_err() {
        return Err(ApiError::Forbidden(
            "禁止审批本人提交的入组申请".to_string(),
        ));
    }
    Ok(())
}

pub async fn approve_join_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(request_id): Path<Uuid>,
    Json(req): Json<DecideJoinReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_join_decision(&state, &auth, request_id).await?;
    let items = state
        .storage
        .governance()
        .decide_join_request(request_id, auth.user_id, true, req.note.trim())
        .await?
        .ok_or_else(|| ApiError::NotFound("入组申请不存在或已处理".to_string()))?;
    Ok(Json(json!(items)))
}

pub async fn reject_join_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(request_id): Path<Uuid>,
    Json(req): Json<DecideJoinReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_join_decision(&state, &auth, request_id).await?;
    let item = state
        .storage
        .governance()
        .decide_join_request(request_id, auth.user_id, false, req.note.trim())
        .await?
        .ok_or_else(|| ApiError::NotFound("入组申请不存在或已处理".to_string()))?;
    Ok(Json(json!(item)))
}

pub async fn withdraw_join_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(request_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_jwt_session(&auth)?;
    let ok = state
        .storage
        .governance()
        .withdraw_join_request(request_id, auth.user_id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("无法撤回该申请".to_string()));
    }
    Ok(Json(json!({ "withdrawn": true })))
}
