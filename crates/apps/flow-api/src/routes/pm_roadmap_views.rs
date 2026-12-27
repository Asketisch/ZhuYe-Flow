#![deny(warnings)]
//! P2-3 项目管理视图路由：迭代周期、模块、关系、命名视图与可清空排期更新（从 `pm_roadmap.rs` 拆分以控制单文件长度）。

use axum::Json;
use axum::extract::{Path, State};
use chrono::NaiveDate;
use flow_domain::RbacAction;
use flow_storage::repos::IssueSchedulePatch;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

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

/// 区分“字段未传”与“显式传 `null` 清空”的反序列化助手。
fn deserialize_nullable<'de, D, T>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::deserialize(de)?))
}

#[derive(Deserialize)]
pub struct UpdateScheduleReq {
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub parent_issue_id: Option<Option<Uuid>>,
    pub sort_order: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub start_date: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub due_date: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub estimate_points: Option<Option<i32>>,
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
    if req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("迭代周期名称不能为空".to_string()));
    }
    if req.end_date < req.start_date {
        return Err(ApiError::BadRequest("结束日期不能早于开始日期".to_string()));
    }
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

pub async fn delete_cycle(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, cycle_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let deleted = state
        .storage
        .pm_views()
        .delete_cycle(project_id, cycle_id)
        .await?;
    Ok(Json(json!({ "deleted": deleted })))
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
        .add_issue_to_cycle(project_id, cycle_id, req.issue_id)
        .await?;
    Ok(Json(json!({ "linked": true })))
}

pub async fn remove_issue_from_cycle(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, cycle_id, issue_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let deleted = state
        .storage
        .pm_views()
        .remove_issue_from_cycle(project_id, cycle_id, issue_id)
        .await?;
    Ok(Json(json!({ "removed": deleted })))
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
    if req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("模块名称不能为空".to_string()));
    }
    if !matches!(
        req.status.as_str(),
        "backlog" | "planned" | "in_progress" | "paused" | "completed" | "cancelled"
    ) {
        return Err(ApiError::BadRequest("模块状态不合法".to_string()));
    }
    if let (Some(s), Some(t)) = (req.start_date, req.target_date)
        && t < s
    {
        return Err(ApiError::BadRequest("目标日期不能早于开始日期".to_string()));
    }
    if let Some(lead_id) = req.lead_user_id {
        crate::routes::ownership::ensure_member_in_project(&state, project_id, lead_id).await?;
    }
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

pub async fn delete_module(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, module_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let deleted = state
        .storage
        .pm_views()
        .delete_module(project_id, module_id)
        .await?;
    Ok(Json(json!({ "deleted": deleted })))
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
        .add_issue_to_module(project_id, module_id, req.issue_id)
        .await?;
    Ok(Json(json!({ "linked": true })))
}

pub async fn remove_issue_from_module(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, module_id, issue_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let deleted = state
        .storage
        .pm_views()
        .remove_issue_from_module(project_id, module_id, issue_id)
        .await?;
    Ok(Json(json!({ "removed": deleted })))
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
    if !matches!(
        req.relation_type.as_str(),
        "duplicate"
            | "relates_to"
            | "blocked_by"
            | "implemented_by"
            | "start_before"
            | "finish_before"
    ) {
        return Err(ApiError::BadRequest("关联关系类型不合法".to_string()));
    }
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

pub async fn delete_relation(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, relation_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let deleted = state
        .storage
        .pm_views()
        .delete_relation(project_id, relation_id)
        .await?;
    Ok(Json(json!({ "deleted": deleted })))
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
    if req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("视图名称不能为空".to_string()));
    }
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

pub async fn delete_view(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, view_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let deleted = state
        .storage
        .pm_views()
        .delete_view(project_id, view_id)
        .await?;
    Ok(Json(json!({ "deleted": deleted })))
}

pub async fn update_issue_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<UpdateScheduleReq>,
) -> Result<Json<Value>, ApiError> {
    if let Some(s) = req.sort_order
        && !s.is_finite()
    {
        return Err(ApiError::BadRequest(
            "sort_order 必须是有限数值".to_string(),
        ));
    }
    if let Some(Some(pts)) = req.estimate_points
        && pts < 0
    {
        return Err(ApiError::BadRequest(
            "estimate_points 不能为负数".to_string(),
        ));
    }
    if let (Some(Some(start)), Some(Some(due))) = (req.start_date, req.due_date)
        && due < start
    {
        return Err(ApiError::BadRequest("截止日期不能早于开始日期".to_string()));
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
    state
        .storage
        .pm_views()
        .patch_issue_schedule(
            issue.project_id,
            issue_id,
            &IssueSchedulePatch {
                parent_issue_id: req.parent_issue_id,
                sort_order: req.sort_order,
                start_date: req.start_date,
                due_date: req.due_date,
                estimate_points: req.estimate_points,
            },
        )
        .await?;
    Ok(Json(json!({ "updated": true })))
}
