//! 工作区协同操作代理接口（文件树、读取、乐观锁编辑、搜索、Git Diff/Log 与诊断命令执行）。

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{PlatformRole, RbacAction};
use flow_storage::{PgEventBus, WORKSPACE_OPS_DONE_CHANNEL};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct WorkspacePathQuery {
    pub path: Option<String>,
}

#[derive(Deserialize)]
pub struct WorkspaceSearchQuery {
    pub q: String,
}

#[derive(Deserialize)]
pub struct WriteWorkspaceFileReq {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub expected_sha256: Option<String>,
}

#[derive(Deserialize)]
pub struct ExecWorkspaceReq {
    pub command: String,
    pub timeout_secs: Option<u64>,
}

/// 投递一条工作区远程操作并等待执行面 Worker 完成回执。
pub(crate) async fn dispatch_workspace_op(
    state: &AppState,
    target_type: &str,
    target_id: Uuid,
    op: &str,
    payload: Value,
    requested_by: Option<Uuid>,
    timeout_secs: u64,
) -> Result<Value, ApiError> {
    let mut done_rx = PgEventBus::spawn_channel_listener(
        state.storage.database_url(),
        WORKSPACE_OPS_DONE_CHANNEL,
    )
    .await
    .ok();

    let row = state
        .storage
        .workspace_ops()
        .enqueue(target_type, target_id, op, payload, requested_by)
        .await?;
    let _ = state.storage.event_bus().notify_workspace_ops().await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.max(3));
    let mut backoff_ms: u64 = 100;
    loop {
        if let Some(latest) = state.storage.workspace_ops().get_by_id(row.id).await? {
            match latest.status.as_str() {
                "succeeded" => return Ok(latest.result.unwrap_or_else(|| json!({}))),
                "failed" => {
                    return Err(ApiError::BadRequest(
                        latest.error.unwrap_or_else(|| "工作区操作失败".to_string()),
                    ));
                }
                _ => {}
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(ApiError::BadRequest(
                "执行面 Worker 未在时限内响应工作区操作，请确认 Worker 在线".to_string(),
            ));
        }
        if let Some(rx) = &mut done_rx {
            let wait_cap = (deadline - now).min(Duration::from_secs(2));
            let _ = tokio::time::timeout(wait_cap, async {
                while let Ok(msg) = rx.recv().await {
                    if msg == row.id.to_string() {
                        break;
                    }
                }
            })
            .await;
        } else {
            let wait_cap = (deadline - now).min(Duration::from_millis(backoff_ms));
            tokio::time::sleep(wait_cap).await;
            backoff_ms = (backoff_ms * 2).min(1000);
        }
    }
}

async fn authorize_run_ws(
    state: &AppState,
    auth: &AuthUser,
    run_id: Uuid,
    action: RbacAction,
) -> Result<(), ApiError> {
    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
    if let Some(pid) = run.project_id {
        require_project_permission(state, auth, pid, action).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("无权操作全局 Run 工作区".to_string()));
    }
    Ok(())
}

async fn authorize_sandbox_ws(
    state: &AppState,
    auth: &AuthUser,
    sandbox_id: Uuid,
    action: RbacAction,
) -> Result<(), ApiError> {
    let sbx = state
        .storage
        .sandboxes()
        .get_by_id(sandbox_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("沙盒实例不存在".to_string()))?;
    if let Some(pid) = sbx.project_id {
        require_project_permission(state, auth, pid, action).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "仅管理员可操作全局沙盒工作区".to_string(),
        ));
    }
    Ok(())
}

pub async fn run_ws_tree(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<WorkspacePathQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "tree",
        json!({ "path": q.path.unwrap_or_default() }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn run_ws_read_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<WorkspacePathQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let path = q
        .path
        .ok_or_else(|| ApiError::BadRequest("缺少 path".to_string()))?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "read_file",
        json!({ "path": path }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn run_ws_write_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<WriteWorkspaceFileReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "write_file",
        json!({ "path": req.path, "content": req.content, "expected_sha256": req.expected_sha256.unwrap_or_default() }),
        Some(auth.user_id),
        15,
    )
    .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            None,
            "run.workspace_edit",
            "run",
            &run_id.to_string(),
            json!({ "ok": true }),
        )
        .await;
    Ok(Json(val))
}

pub async fn run_ws_search(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<WorkspaceSearchQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "search",
        json!({ "q": q.q }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn run_ws_diff(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "diff",
        json!({}),
        Some(auth.user_id),
        20,
    )
    .await?;
    Ok(Json(val))
}

pub async fn run_ws_git_log(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "git_log",
        json!({}),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn run_ws_exec(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<ExecWorkspaceReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_run_ws(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let t = req.timeout_secs.unwrap_or(60).clamp(1, 300);
    let val = dispatch_workspace_op(
        &state,
        "run",
        run_id,
        "exec",
        json!({ "command": req.command, "timeout_secs": t }),
        Some(auth.user_id),
        t + 10,
    )
    .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            None,
            "run.workspace_exec",
            "run",
            &run_id.to_string(),
            json!({ "command": req.command }),
        )
        .await;
    Ok(Json(val))
}

pub async fn sbx_ws_tree(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
    Query(q): Query<WorkspacePathQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "tree",
        json!({ "path": q.path.unwrap_or_default() }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn sbx_ws_read_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
    Query(q): Query<WorkspacePathQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::ReadProject).await?;
    let path = q
        .path
        .ok_or_else(|| ApiError::BadRequest("缺少 path".to_string()))?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "read_file",
        json!({ "path": path }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn sbx_ws_write_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
    Json(req): Json<WriteWorkspaceFileReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::TriggerAndOperateRun).await?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "write_file",
        json!({ "path": req.path, "content": req.content, "expected_sha256": req.expected_sha256.unwrap_or_default() }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn sbx_ws_diff(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "diff",
        json!({}),
        Some(auth.user_id),
        20,
    )
    .await?;
    Ok(Json(val))
}

/// 在沙箱工作区中检索文本内容。
pub async fn sbx_ws_search(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
    Query(q): Query<WorkspaceSearchQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "search",
        json!({ "q": q.q }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

/// 读取沙箱工作区的最近 Git 提交记录。
pub async fn sbx_ws_git_log(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::ReadProject).await?;
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "git_log",
        json!({}),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn sbx_ws_exec(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(sandbox_id): Path<Uuid>,
    Json(req): Json<ExecWorkspaceReq>,
) -> Result<Json<Value>, ApiError> {
    authorize_sandbox_ws(&state, &auth, sandbox_id, RbacAction::TriggerAndOperateRun).await?;
    let t = req.timeout_secs.unwrap_or(60).clamp(1, 300);
    let val = dispatch_workspace_op(
        &state,
        "sandbox",
        sandbox_id,
        "exec",
        json!({ "command": req.command, "timeout_secs": t }),
        Some(auth.user_id),
        t + 10,
    )
    .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            None,
            "sandbox.workspace_exec",
            "sandbox",
            &sandbox_id.to_string(),
            json!({ "command": req.command }),
        )
        .await;
    Ok(Json(val))
}
