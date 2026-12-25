#![deny(warnings)]
//! 远程执行机（Runners）绑定、心跳保活、运行时探针报告与异步控制任务接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use chrono::{Duration, Utc};
use flow_domain::RbacAction;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission, sha256_hex};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CreateBindCodeReq {
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_ttl_mins")]
    pub ttl_minutes: i64,
}

fn default_ttl_mins() -> i64 {
    30
}

#[derive(Deserialize)]
pub struct RegisterRunnerReq {
    pub bind_code: String,
    pub name: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub os_arch: String,
    #[serde(default)]
    pub runtimes: Value,
    #[serde(default)]
    pub capabilities: Value,
}

#[derive(Deserialize)]
pub struct ListRunnersQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct UpdateRunnerReq {
    pub name: Option<String>,
    pub run_limit: Option<i32>,
    pub allow_privileged_sandbox: Option<bool>,
    pub status: Option<String>,
}

#[derive(Deserialize)]
pub struct HeartbeatReq {
    #[serde(default)]
    pub active_runs: i32,
    pub runtimes: Option<Value>,
}

#[derive(Deserialize)]
pub struct EnqueueRunnerTaskReq {
    pub action: String,
    pub run_id: Option<Uuid>,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Deserialize)]
pub struct CompleteRunnerTaskReq {
    pub succeeded: bool,
    #[serde(default)]
    pub result: Value,
    pub error: Option<String>,
}

async fn authenticate_runner(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<flow_storage::RunnerRow, ApiError> {
    let raw = headers
        .get("X-Runner-Token")
        .or_else(|| headers.get(axum::http::header::AUTHORIZATION))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.strip_prefix("Bearer ").unwrap_or(s).trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::Unauthorized("缺少 X-Runner-Token".to_string()))?;
    let hash = sha256_hex(raw.as_bytes());
    let runner = state
        .storage
        .runners()
        .find_by_token_hash(&hash)
        .await?
        .ok_or_else(|| ApiError::Unauthorized("Runner Token 无效".to_string()))?;
    if runner.status == "disabled" {
        return Err(ApiError::Forbidden("该 Runner 已被管理员禁用".to_string()));
    }
    Ok(runner)
}

pub async fn create_bind_code(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateBindCodeReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_project_or_admin(
        &state,
        &auth,
        req.project_id,
        RbacAction::ManageProjectMembers,
    )
    .await?;
    let plain_code = format!("zf_bind_{}", Uuid::new_v4().simple());
    let prefix = plain_code[..14].to_string();
    let hash = sha256_hex(plain_code.as_bytes());
    let expires_at = Utc::now() + Duration::minutes(req.ttl_minutes.clamp(5, 1440));
    let row = state
        .storage
        .runners()
        .create_bind_code(
            &hash,
            &prefix,
            auth.user_id,
            req.project_id,
            req.label.trim(),
            expires_at,
        )
        .await?;
    Ok(Json(json!({ "bind_code": plain_code, "record": row })))
}

pub async fn register_runner(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RegisterRunnerReq>,
) -> Result<Json<Value>, ApiError> {
    crate::auth_policy::enforce_public_rate_limit(
        "runner_register",
        &headers,
        req.bind_code.trim(),
    )?;
    if req.bind_code.trim().is_empty() || req.name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "bind_code 与 name 不能为空".to_string(),
        ));
    }
    let code_hash = sha256_hex(req.bind_code.trim().as_bytes());
    let runner_token = format!("zf_run_{}", Uuid::new_v4().simple());
    let token_hash = sha256_hex(runner_token.as_bytes());
    let runtimes = if req.runtimes.is_array() {
        req.runtimes
    } else {
        json!([])
    };
    let caps = if req.capabilities.is_object() {
        req.capabilities
    } else {
        json!({})
    };
    let runner = state
        .storage
        .runners()
        .register_with_bind_code(
            &code_hash,
            req.name.trim(),
            req.hostname.trim(),
            req.os_arch.trim(),
            &token_hash,
            runtimes,
            caps,
        )
        .await?
        .ok_or_else(|| ApiError::Unauthorized("绑定码无效、已使用或已过期".to_string()))?;
    Ok(Json(
        json!({ "runner": runner, "runner_token": runner_token }),
    ))
}

pub async fn list_runners(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListRunnersQuery>,
) -> Result<Json<Value>, ApiError> {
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
    }
    let is_admin = crate::authz::require_platform_admin(&auth).is_ok();
    let items = state
        .storage
        .runners()
        .list_runners_for_user(auth.user_id, is_admin, effective_pid)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn update_runner(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateRunnerReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let row = state
        .storage
        .runners()
        .update_runner_settings(
            id,
            req.name.as_deref(),
            req.run_limit,
            req.allow_privileged_sandbox,
            req.status.as_deref(),
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("Runner 不存在".to_string()))?;
    Ok(Json(json!(row)))
}

pub async fn delete_runner(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let ok = state.storage.runners().delete_runner(id).await?;
    if !ok {
        return Err(ApiError::NotFound("Runner 不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn runner_heartbeat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<HeartbeatReq>,
) -> Result<Json<Value>, ApiError> {
    let r = authenticate_runner(&state, &headers).await?;
    let updated = state
        .storage
        .runners()
        .heartbeat(r.id, req.active_runs, req.runtimes)
        .await?
        .ok_or_else(|| ApiError::NotFound("Runner 不存在".to_string()))?;
    // 心跳响应附带待领任务数（即时派发提示）：Runner 无需等待轮询周期即可感知新任务。
    let pending_tasks = state.storage.runners().pending_task_hint(r.id).await?;
    let mut body = json!(updated);
    body["pending_tasks"] = json!(pending_tasks);
    Ok(Json(body))
}

pub async fn poll_runner_task(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let r = authenticate_runner(&state, &headers).await?;
    let task = state.storage.runners().poll_next_task(r.id).await?;
    Ok(Json(json!({ "task": task })))
}

pub async fn complete_runner_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
    Json(req): Json<CompleteRunnerTaskReq>,
) -> Result<Json<Value>, ApiError> {
    let r = authenticate_runner(&state, &headers).await?;
    let res = if req.result.is_object() {
        req.result
    } else {
        json!({})
    };
    let task = state
        .storage
        .runners()
        .complete_task(task_id, r.id, req.succeeded, res, req.error.as_deref())
        .await?
        .ok_or_else(|| ApiError::NotFound("Runner 任务不存在".to_string()))?;
    Ok(Json(json!(task)))
}

pub async fn enqueue_runner_task(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(runner_id): Path<Uuid>,
    Json(req): Json<EnqueueRunnerTaskReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let task = state
        .storage
        .runners()
        .enqueue_task(
            runner_id,
            req.run_id,
            req.action.trim(),
            if req.payload.is_object() {
                req.payload
            } else {
                json!({})
            },
        )
        .await?;
    Ok(Json(json!(task)))
}

pub async fn list_runner_tasks(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(runner_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let items = state.storage.runners().list_tasks(runner_id).await?;
    Ok(Json(json!({ "items": items })))
}
