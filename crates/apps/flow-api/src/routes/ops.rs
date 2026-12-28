#![deny(warnings)]
//! Webhook 触发器、定时任务调度管理、审计日志与 OpenAPI 元信息接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use chrono::{Duration, Utc};
use flow_domain::RbacAction;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission, sha256_hex};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CreateWebhookReq {
    pub workflow_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub default_inputs: serde_json::Value,
}

#[derive(Deserialize)]
pub struct CreateScheduleReq {
    pub workflow_id: Uuid,
    pub name: String,
    pub cron_expr: String,
    #[serde(default)]
    pub default_inputs: serde_json::Value,
}

#[derive(Deserialize)]
pub struct AuditQuery {
    pub project_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn list_webhooks(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.ops().list_webhooks(project_id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateWebhookReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let wf = state
        .storage
        .workflows()
        .get_by_id(req.workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联工作流不存在".to_string()))?;
    if wf.project_id != Some(project_id) {
        return Err(ApiError::NotFound("工作流不属于当前项目".to_string()));
    }
    let clean_name = req.name.trim();
    if clean_name.is_empty() {
        return Err(ApiError::BadRequest("Webhook 名称不能为空".to_string()));
    }
    let existing = state.storage.ops().list_webhooks(project_id).await?;
    if existing
        .iter()
        .any(|w| w.enabled && w.name.eq_ignore_ascii_case(clean_name))
    {
        return Err(ApiError::Conflict(format!(
            "当前项目已存在同名活跃 Webhook `{clean_name}`"
        )));
    }
    let secret = format!("zf_whsec_{}", Uuid::new_v4().simple());
    let hash = sha256_hex(secret.as_bytes());
    let row = state
        .storage
        .ops()
        .create_webhook(
            project_id,
            req.workflow_id,
            req.name.trim(),
            &hash,
            if req.default_inputs.is_object() {
                req.default_inputs
            } else {
                serde_json::json!({})
            },
        )
        .await?;
    Ok(Json(serde_json::json!({
        "webhook": row,
        "secret": secret,
    })))
}

pub async fn trigger_webhook(
    State(state): State<AppState>,
    Path(webhook_id): Path<Uuid>,
    headers: HeaderMap,
    Json(payload): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wh_key = webhook_id.to_string();
    crate::auth_policy::enforce_public_rate_limit("webhook", &headers, &wh_key)?;
    let provided = headers
        .get("x-zhuye-flow-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let got_hash = sha256_hex(provided.as_bytes());
    // 无论 Webhook 不存在、已禁用还是密钥不匹配，一律返回统一 401，防止枚举有效 Webhook ID。
    let Some(wh) = state.storage.ops().get_webhook(webhook_id).await? else {
        let _ = flow_domain::constant_time_eq(got_hash.as_bytes(), got_hash.as_bytes());
        return Err(ApiError::Unauthorized("Webhook 校验失败".to_string()));
    };
    if !wh.enabled || !flow_domain::constant_time_eq(got_hash.as_bytes(), wh.secret_hash.as_bytes())
    {
        return Err(ApiError::Unauthorized("Webhook 校验失败".to_string()));
    }

    let wf = state
        .storage
        .workflows()
        .get_by_id(wh.workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联工作流不存在".to_string()))?;
    if wf.project_id != Some(wh.project_id) {
        return Err(ApiError::Forbidden(
            "Webhook 关联工作流归属异常".to_string(),
        ));
    }

    let mut merged_inputs = wh.default_inputs.as_object().cloned().unwrap_or_default();
    if let Some(obj) = payload.as_object() {
        for (k, v) in obj {
            merged_inputs.insert(k.clone(), v.clone());
        }
    }
    // Webhook 为系统身份触发：冻结/落库/广播/审计走统一入口，无用户预检。
    let run = flow_storage::run_launch::launch_run(
        &state.storage,
        flow_storage::run_launch::LaunchRequest {
            workflow: wf,
            inputs: serde_json::Value::Object(merged_inputs),
            variables: serde_json::json!({ "_unattended": true }),
            parent_run_id: None,
            triggered_by: None,
            preflight_user: None,
            available_harnesses: None,
            repository_id: None,
            base_branch: None,
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "run_id": run.id, "status": run.status }),
    ))
}

pub async fn delete_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, webhook_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let wh = state
        .storage
        .ops()
        .get_webhook(webhook_id)
        .await?
        .filter(|w| w.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("Webhook 不存在".to_string()))?;
    state.storage.ops().delete_webhook(wh.id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn list_schedules(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .schedules_ext()
        .list_schedules(project_id)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateScheduleReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    if req.cron_expr.split_whitespace().count() != 5 {
        return Err(ApiError::BadRequest(
            "Cron 表达式必须包含 5 个字段（分 时 日 月 周）".to_string(),
        ));
    }
    let wf = state
        .storage
        .workflows()
        .get_by_id(req.workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联工作流不存在".to_string()))?;
    if wf.project_id != Some(project_id) {
        return Err(ApiError::NotFound("工作流不属于当前项目".to_string()));
    }
    let row = state
        .storage
        .schedules_ext()
        .create_schedule(
            project_id,
            req.workflow_id,
            req.name.trim(),
            req.cron_expr.trim(),
            if req.default_inputs.is_object() {
                req.default_inputs
            } else {
                serde_json::json!({})
            },
            Utc::now() + Duration::minutes(1),
        )
        .await?;
    Ok(Json(serde_json::json!(row)))
}

#[derive(Deserialize)]
pub struct ToggleScheduleReq {
    pub enabled: bool,
}

pub async fn toggle_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, schedule_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<ToggleScheduleReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let sched = state
        .storage
        .schedules_ext()
        .get_schedule(schedule_id)
        .await?
        .filter(|s| s.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("定时任务不存在".to_string()))?;
    let row = state
        .storage
        .schedules_ext()
        .toggle_schedule(sched.id, req.enabled)
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn delete_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, schedule_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let sched = state
        .storage
        .schedules_ext()
        .get_schedule(schedule_id)
        .await?
        .filter(|s| s.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("定时任务不存在".to_string()))?;
    state
        .storage
        .schedules_ext()
        .delete_schedule(sched.id)
        .await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn trigger_schedule_now(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, schedule_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let sched = state
        .storage
        .schedules_ext()
        .get_schedule(schedule_id)
        .await?
        .filter(|s| s.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("定时任务不存在".to_string()))?;
    let wf = state
        .storage
        .workflows()
        .get_by_id(sched.workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联工作流不存在".to_string()))?;
    if wf.project_id != Some(project_id) {
        return Err(ApiError::Forbidden(
            "定时任务关联工作流归属异常".to_string(),
        ));
    }

    // 「立即跑」与手动触发同权：补齐预检与分支校验（此前该路径绕过两者）。
    let run = flow_storage::run_launch::launch_run(
        &state.storage,
        flow_storage::run_launch::LaunchRequest {
            workflow: wf,
            inputs: sched.default_inputs,
            variables: serde_json::json!({}),
            parent_run_id: None,
            triggered_by: Some(auth.user_id),
            preflight_user: Some(auth.user_id),
            available_harnesses: Some(flow_protocol::supported_harness_keys()),
            repository_id: None,
            base_branch: None,
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "run_id": run.id, "status": run.status }),
    ))
}

pub async fn list_audit_logs(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AuditQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = match (auth.token_project_id, q.project_id) {
        (Some(bound), Some(req_pid)) if bound != req_pid => {
            return Err(ApiError::Forbidden(
                "当前 Token 仅绑定至指定项目".to_string(),
            ));
        }
        (Some(bound), _) => Some(bound),
        (None, req_pid) => req_pid,
    };
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let items = state
        .storage
        .ops()
        .list_audit_logs(effective_pid, q.limit.unwrap_or(100).clamp(1, 500))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn openapi_spec() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "openapi": "3.0.3",
        "info": { "title": "ZhuYe-Flow Control Plane API", "version": "0.1.0" },
        "paths": {
            "/healthz": {},
            "/api/v1/auth/register": {},
            "/api/v1/auth/login": {},
            "/api/v1/auth/refresh": {},
            "/api/v1/projects": {},
            "/api/v1/credentials": {},
            "/api/v1/workflows": {},
            "/api/v1/workflows/{id}/runs": {},
            "/api/v1/runs/{id}/events": {},
            "/api/v1/sandboxes": {},
            "/api/v1/sandboxes/{id}": {},
            "/api/v1/approvals": {},
            "/api/v1/approvals/{id}/decide": {}
        }
    }))
}
