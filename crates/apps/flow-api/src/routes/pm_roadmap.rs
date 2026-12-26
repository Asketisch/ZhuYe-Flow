#![deny(warnings)]
//! P1-1 / P2-3 项目管理扩展路由：多态指派、看板交接规则、自唤醒、迭代周期、模块、关系与命名视图。

use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, NaiveDate, Utc};
use flow_domain::{RbacAction, intersect_actor_scopes};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct AssignActorReq {
    pub assignee_type: String,
    pub assignee_ref_id: Option<Uuid>,
    pub return_to_user_id: Option<Uuid>,
    #[serde(default)]
    pub user_scopes: Vec<String>,
    #[serde(default)]
    pub role_scopes: Vec<String>,
}

#[derive(Deserialize)]
pub struct UpsertHandoffRuleReq {
    pub from_status: String,
    pub to_status: String,
    pub target_workflow_id: Option<Uuid>,
    pub handler_role_id: Option<Uuid>,
    #[serde(default = "default_true")]
    pub auto_dispatch_confirm: bool,
    pub next_status: Option<String>,
    pub back_status: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
pub struct CreateWakeupReq {
    pub kind: String,
    pub schedule_expr: Option<String>,
    pub next_fire_at: Option<DateTime<Utc>>,
    pub target_role_id: Option<Uuid>,
    #[serde(default)]
    pub payload_json: Value,
}

#[derive(Deserialize)]
pub struct CreateCycleReq {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

#[derive(Deserialize)]
pub struct LinkIssueReq {
    pub issue_id: Uuid,
}

#[derive(Deserialize)]
pub struct CreateModuleReq {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_planned")]
    pub status: String,
    pub start_date: Option<NaiveDate>,
    pub target_date: Option<NaiveDate>,
    pub lead_user_id: Option<Uuid>,
}

fn default_planned() -> String {
    "planned".to_string()
}

#[derive(Deserialize)]
pub struct CreateRelationReq {
    pub src_issue_id: Uuid,
    pub dst_issue_id: Uuid,
    pub relation_type: String,
}

#[derive(Deserialize)]
pub struct CreateViewReq {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub filters_json: Value,
    #[serde(default)]
    pub rich_filters_json: Value,
    #[serde(default)]
    pub display_filters_json: Value,
    #[serde(default)]
    pub display_properties_json: Value,
}

#[derive(Deserialize)]
pub struct UpdateScheduleReq {
    pub parent_issue_id: Option<Uuid>,
    pub sort_order: Option<f64>,
    pub start_date: Option<NaiveDate>,
    pub due_date: Option<NaiveDate>,
    pub estimate_points: Option<i32>,
}

/// 更新需求多态责任人，并计算触发人与角色的授权交集。
pub async fn assign_actor(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<AssignActorReq>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(req.assignee_type.as_str(), "user" | "agent_role" | "squad") {
        return Err(ApiError::BadRequest("assignee_type 不合法".to_string()));
    }
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let effective_scopes = if req.assignee_type == "agent_role" {
        intersect_actor_scopes(&req.user_scopes, &req.role_scopes)
    } else {
        req.user_scopes.clone()
    };
    let ret_user = req.return_to_user_id.or(Some(auth.user_id));
    state
        .storage
        .pm_handoff()
        .assign_actor(issue_id, &req.assignee_type, req.assignee_ref_id, ret_user)
        .await?;
    let _ = state
        .storage
        .activity_refs()
        .record_activity(
            issue.project_id,
            "issue",
            &issue_id.to_string(),
            "user",
            Some(&auth.user_id.to_string()),
            "assigned_actor",
            &json!({ "assignee_type": req.assignee_type, "assignee_ref_id": req.assignee_ref_id }),
            &format!("已将需求指派给 {} 对象", req.assignee_type),
        )
        .await;
    Ok(Json(json!({
        "issue_id": issue_id,
        "assignee_type": req.assignee_type,
        "assignee_ref_id": req.assignee_ref_id,
        "return_to_user_id": ret_user,
        "effective_scopes": effective_scopes,
    })))
}

pub async fn list_handoff_rules(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_handoff().list_rules(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn upsert_handoff_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<UpsertHandoffRuleReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let rule = state
        .storage
        .pm_handoff()
        .upsert_rule(
            project_id,
            req.from_status.trim(),
            req.to_status.trim(),
            req.target_workflow_id,
            req.handler_role_id,
            req.auto_dispatch_confirm,
            req.next_status.as_deref(),
            req.back_status.as_deref(),
            req.enabled,
        )
        .await?;
    Ok(Json(json!(rule)))
}

pub async fn delete_handoff_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, rule_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let deleted = state.storage.pm_handoff().delete_rule(rule_id).await?;
    Ok(Json(json!({ "deleted": deleted })))
}

pub async fn list_wakeups(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(&state, &auth, issue.project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_handoff().list_wakeups(issue_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_wakeup(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<CreateWakeupReq>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(req.kind.as_str(), "event" | "at" | "every" | "cron") {
        return Err(ApiError::BadRequest("wakeup kind 不合法".to_string()));
    }
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let item = state
        .storage
        .pm_handoff()
        .create_wakeup(
            issue.project_id,
            issue_id,
            &req.kind,
            req.schedule_expr.as_deref(),
            req.next_fire_at,
            req.target_role_id,
            &req.payload_json,
        )
        .await?;
    Ok(Json(json!(item)))
}

pub async fn list_cycles(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_views().list_cycles(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_cycle(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateCycleReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let item = state
        .storage
        .pm_views()
        .create_cycle(
            project_id,
            req.name.trim(),
            req.description.trim(),
            req.start_date,
            req.end_date,
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(json!(item)))
}

pub async fn add_issue_to_cycle(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, cycle_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<LinkIssueReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    state
        .storage
        .pm_views()
        .add_issue_to_cycle(cycle_id, req.issue_id)
        .await?;
    Ok(Json(json!({ "linked": true })))
}

pub async fn list_modules(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_views().list_modules(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_module(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateModuleReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let item = state
        .storage
        .pm_views()
        .create_module(
            project_id,
            req.name.trim(),
            req.description.trim(),
            &req.status,
            req.start_date,
            req.target_date,
            req.lead_user_id,
        )
        .await?;
    Ok(Json(json!(item)))
}

pub async fn add_issue_to_module(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, module_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<LinkIssueReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    state
        .storage
        .pm_views()
        .add_issue_to_module(module_id, req.issue_id)
        .await?;
    Ok(Json(json!({ "linked": true })))
}

pub async fn list_relations(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_views().list_relations(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_relation(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateRelationReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let item = state
        .storage
        .pm_views()
        .create_relation(
            project_id,
            req.src_issue_id,
            req.dst_issue_id,
            &req.relation_type,
        )
        .await?;
    Ok(Json(json!(item)))
}

pub async fn list_views(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.pm_views().list_views(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_view(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateViewReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let item = state
        .storage
        .pm_views()
        .create_view(
            project_id,
            req.name.trim(),
            req.description.trim(),
            &req.filters_json,
            &req.rich_filters_json,
            &req.display_filters_json,
            &req.display_properties_json,
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(json!(item)))
}

pub async fn update_issue_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<UpdateScheduleReq>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    state
        .storage
        .pm_views()
        .update_issue_schedule(
            issue_id,
            req.parent_issue_id,
            req.sort_order,
            req.start_date,
            req.due_date,
            req.estimate_points,
        )
        .await?;
    Ok(Json(json!({ "updated": true })))
}
