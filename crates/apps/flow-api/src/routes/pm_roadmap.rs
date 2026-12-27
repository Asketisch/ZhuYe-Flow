#![deny(warnings)]
//! P1-1 / P2-3 项目管理扩展路由：多态指派、看板交接规则、自唤醒、迭代周期、模块、关系与命名视图。

use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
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

/// 更新需求多态责任人，并基于服务端真实 RBAC 角色计算授权范围（绝不信任客户端自报 scopes）。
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
    if let Some(ref_id) = req.assignee_ref_id {
        match req.assignee_type.as_str() {
            "user" => {
                crate::routes::ownership::ensure_member_in_project(
                    &state,
                    issue.project_id,
                    ref_id,
                )
                .await?;
            }
            "agent_role" => {
                crate::routes::ownership::ensure_role_visible_in_project(
                    &state,
                    issue.project_id,
                    ref_id,
                )
                .await?;
            }
            _ => {}
        }
    }
    let ret_user = if let Some(uid) = req.return_to_user_id {
        crate::routes::ownership::ensure_member_in_project(&state, issue.project_id, uid).await?;
        Some(uid)
    } else {
        Some(auth.user_id)
    };
    let member_role = state
        .storage
        .projects()
        .get_member_role(issue.project_id, auth.user_id)
        .await?;
    let server_user_scopes: Vec<String> = match (
        auth.platform_role == flow_domain::PlatformRole::PlatformAdmin,
        member_role.as_deref(),
    ) {
        (true, _) | (_, Some("owner")) => vec!["read", "operate", "edit", "approve", "admin"],
        (_, Some("maintainer")) => vec!["read", "operate", "edit", "approve"],
        (_, Some("operator")) => vec!["read", "operate"],
        _ => vec!["read"],
    }
    .into_iter()
    .map(ToString::to_string)
    .collect();
    let effective_scopes = if req.assignee_type == "agent_role" {
        let role_scopes = vec!["read".to_string(), "operate".to_string()];
        intersect_actor_scopes(&server_user_scopes, &role_scopes)
    } else {
        server_user_scopes
    };
    state
        .storage
        .pm_handoff()
        .assign_actor(issue_id, &req.assignee_type, req.assignee_ref_id, ret_user)
        .await?;
    if let Err(err) = state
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
        .await
    {
        tracing::warn!(issue_id = %issue_id, error = %err, "记录 assigned_actor 活动失败");
    }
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
    if let Some(wf_id) = req.target_workflow_id {
        crate::routes::ownership::ensure_workflow_visible_in_project(&state, project_id, wf_id)
            .await?;
    }
    if let Some(role_id) = req.handler_role_id {
        crate::routes::ownership::ensure_role_visible_in_project(&state, project_id, role_id)
            .await?;
    }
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
    let deleted = state
        .storage
        .pm_handoff()
        .delete_rule(project_id, rule_id)
        .await?;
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
    if let Some(role_id) = req.target_role_id {
        crate::routes::ownership::ensure_role_visible_in_project(&state, issue.project_id, role_id)
            .await?;
    }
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
