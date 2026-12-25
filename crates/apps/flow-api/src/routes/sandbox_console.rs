#![deny(warnings)]
//! Docker 沙箱环境模板、配置更新、扩展生命周期控制与运行控制台观测/终端路由。
//!
//! 严格遵守分层红线：`flow-api` 不挂载 `docker.sock`、不依赖执行面 crate，
//! 所有日志/指标/终端实时流均经 PostgreSQL `sandbox_console_*` 表与 `LISTEN/NOTIFY` 由 Worker 中继。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, compute_sandbox_spec_hash, validate_sandbox_spec};
use flow_protocol::{SandboxMode, SandboxSpec, SandboxStatus};
use flow_storage::NewSandboxParams;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::workspace::dispatch_workspace_op;

#[derive(Deserialize)]
pub struct ProfileReq {
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub spec: SandboxSpec,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Deserialize)]
pub struct UpdateSandboxSpecReq {
    pub name: Option<String>,
    pub spec: SandboxSpec,
    pub profile_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct ConsoleListQuery {
    pub project_id: Option<Uuid>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct LogsQuery {
    pub tail: Option<usize>,
    #[serde(default = "default_true")]
    pub timestamps: bool,
}

#[derive(Deserialize)]
pub struct GcReq {
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default = "default_failed_ttl_hours")]
    pub failed_ttl_hours: i32,
}

fn default_true() -> bool {
    true
}

fn default_failed_ttl_hours() -> i32 {
    24
}

pub(crate) async fn authorize_sbx(
    state: &AppState,
    auth: &AuthUser,
    id: Uuid,
    action: RbacAction,
) -> Result<flow_storage::SandboxRow, ApiError> {
    let row = state
        .storage
        .sandboxes()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("沙箱实例不存在".to_string()))?;
    if let Some(pid) = row.project_id {
        require_project_permission(state, auth, pid, action).await?;
    } else {
        crate::authz::require_platform_admin(auth)?;
    }
    Ok(row)
}

pub async fn list_profiles(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ConsoleListQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let items = state
        .storage
        .sandbox_profiles()
        .list_for_project(effective_pid, true)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ProfileReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    validate_sandbox_spec(&req.spec, false).map_err(ApiError::BadRequest)?;
    let row = state
        .storage
        .sandbox_profiles()
        .create(
            req.project_id,
            req.key.trim(),
            req.name.trim(),
            req.description.trim(),
            &req.spec,
            req.is_default,
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn update_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ProfileReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = state
        .storage
        .sandbox_profiles()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("沙箱模板不存在".to_string()))?;
    if let Some(pid) = existing.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    validate_sandbox_spec(&req.spec, false).map_err(ApiError::BadRequest)?;
    let updated = state
        .storage
        .sandbox_profiles()
        .update(
            id,
            req.name.trim(),
            req.description.trim(),
            &req.spec,
            req.is_default,
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("沙箱模板不存在".to_string()))?;
    Ok(Json(serde_json::json!(updated)))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = state
        .storage
        .sandbox_profiles()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("沙箱模板不存在".to_string()))?;
    if let Some(pid) = existing.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let deleted = state.storage.sandbox_profiles().delete(id).await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

/// 更新已创建沙箱的配置，并计算新哈希以提示漂移/重建。
pub async fn patch_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateSandboxSpecReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _existing = authorize_sbx(&state, &auth, id, RbacAction::EditWorkflowAndCatalog).await?;
    validate_sandbox_spec(&req.spec, false).map_err(ApiError::BadRequest)?;
    let new_hash = compute_sandbox_spec_hash(&req.spec);
    let updated = state
        .storage
        .sandboxes()
        .update_spec(
            id,
            req.name.as_deref(),
            &req.spec,
            &new_hash,
            req.profile_id,
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("沙箱不存在或已销毁".to_string()))?;
    let meta = state.storage.sandboxes().get_runtime_meta(id).await?;
    let drifted = meta
        .as_ref()
        .and_then(|m| m.runtime_snapshot.as_ref())
        .and_then(|s| s.get("spec_hash"))
        .and_then(|v| v.as_str())
        .is_some_and(|act| act != new_hash);
    Ok(Json(serde_json::json!({
        "sandbox": updated,
        "spec_hash": new_hash,
        "drifted": drifted,
        "meta": meta,
    })))
}

pub async fn transition_sandbox(
    state: AppState,
    auth: AuthUser,
    id: Uuid,
    target: SandboxStatus,
    audit_action: &str,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = authorize_sbx(&state, &auth, id, RbacAction::TriggerAndOperateRun).await?;
    if existing.mode != "persistent" {
        return Err(ApiError::BadRequest(
            "仅常驻沙盒支持该生命周期操作".to_string(),
        ));
    }
    let updated = state
        .storage
        .sandboxes()
        .request_extended_status(id, target)
        .await?
        .ok_or_else(|| ApiError::Conflict("沙箱正忙或已销毁".to_string()))?;
    let _ = state.storage.event_bus().notify_sandbox_ops().await;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            updated.project_id,
            audit_action,
            "sandbox",
            &id.to_string(),
            serde_json::json!({ "status": updated.status }),
        )
        .await;
    Ok(Json(serde_json::json!(updated)))
}

pub async fn pause_sandbox(
    st: State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    transition_sandbox(
        st.0,
        auth,
        id,
        SandboxStatus::PauseRequested,
        "sandbox.pause_requested",
    )
    .await
}
pub async fn unpause_sandbox(
    st: State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    transition_sandbox(
        st.0,
        auth,
        id,
        SandboxStatus::UnpauseRequested,
        "sandbox.unpause_requested",
    )
    .await
}
pub async fn restart_sandbox(
    st: State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    transition_sandbox(
        st.0,
        auth,
        id,
        SandboxStatus::RestartRequested,
        "sandbox.restart_requested",
    )
    .await
}
pub async fn recreate_sandbox(
    st: State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    transition_sandbox(
        st.0,
        auth,
        id,
        SandboxStatus::RecreateRequested,
        "sandbox.recreate_requested",
    )
    .await
}

/// 从现有常驻沙箱克隆新沙箱记录（保留源 ID 与配置）。
pub async fn clone_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let src = authorize_sbx(&state, &auth, id, RbacAction::EditWorkflowAndCatalog).await?;
    let spec: SandboxSpec = serde_json::from_value(src.spec_json).unwrap_or_default();
    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    let key = format!("{}-{suffix}", src.key.chars().take(50).collect::<String>());
    let row = state
        .storage
        .sandboxes()
        .create_sandbox(NewSandboxParams {
            project_id: src.project_id,
            key: key.clone(),
            name: format!("{} (克隆)", src.name),
            mode: SandboxMode::Persistent,
            driver: src.driver,
            image: src.image,
            workspace_path: None,
            container_name: None,
            source_sandbox_id: Some(src.id),
            bound_run_id: None,
            spec,
            created_by: Some(auth.user_id),
        })
        .await?;
    let _ = state.storage.event_bus().notify_sandbox_ops().await;
    Ok(Json(serde_json::json!(row)))
}

/// 返回沙箱控制台详情（Inspect 脱敏快照、最新 Stats 与配置漂移标记）。
pub async fn get_sandbox_inspect(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = authorize_sbx(&state, &auth, id, RbacAction::ReadProject).await?;
    let meta = state.storage.sandboxes().get_runtime_meta(id).await?;
    let spec: SandboxSpec = serde_json::from_value(row.spec_json.clone()).unwrap_or_default();
    let expected_hash = compute_sandbox_spec_hash(&spec);
    Ok(Json(serde_json::json!({
        "sandbox": row,
        "meta": meta,
        "expected_spec_hash": expected_hash,
    })))
}

pub async fn list_sandbox_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<ConsoleListQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _row = authorize_sbx(&state, &auth, id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .sandbox_events()
        .list_recent(id, q.limit.unwrap_or(100).clamp(1, 500))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

/// 查询执行面 Worker 的 Docker 运行时探测信息与可用镜像列表。
pub async fn get_sandbox_runtime_info(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let info = dispatch_workspace_op(
        &state,
        "sandbox",
        Uuid::nil(),
        "runtime_info",
        serde_json::json!({}),
        Some(auth.user_id),
        10,
    )
    .await?;
    Ok(Json(info))
}

/// 读取沙箱容器内实时进程列表（经 Worker 执行 `docker top` 并脱敏）。
pub async fn get_sandbox_top(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _row = authorize_sbx(&state, &auth, id, RbacAction::ReadProject).await?;
    let res = dispatch_workspace_op(
        &state,
        "sandbox",
        id,
        "top",
        serde_json::json!({}),
        Some(auth.user_id),
        10,
    )
    .await?;
    Ok(Json(res))
}

/// 读取脱敏后的容器历史日志（支持 tail 与时间戳）。
pub async fn get_sandbox_logs(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<LogsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _row = authorize_sbx(&state, &auth, id, RbacAction::ReadProject).await?;
    let res = dispatch_workspace_op(
        &state,
        "sandbox",
        id,
        "logs",
        serde_json::json!({
            "tail": q.tail.unwrap_or(200).clamp(1, 5000),
            "timestamps": q.timestamps,
        }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(res))
}

/// 预览或执行可回收临时沙箱清单（dry-run 仅统计不删除）。
pub async fn gc_sandboxes(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<GcReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let candidates = state
        .storage
        .sandboxes()
        .list_gc_candidates(req.failed_ttl_hours.clamp(1, 24 * 365))
        .await?;
    let mut items = Vec::new();
    for row in &candidates {
        if !req.dry_run {
            let _ = state
                .storage
                .sandboxes()
                .request_status(row.id, SandboxStatus::DestroyRequested)
                .await;
        }
        items.push(serde_json::json!({
            "sandbox_id": row.id,
            "target": row.container_name.clone().unwrap_or_else(|| row.key.clone()),
            "action": if req.dry_run { "preview_remove" } else { "destroy_requested" },
            "status": row.status,
            "bound_run_id": row.bound_run_id,
        }));
    }
    if !req.dry_run {
        let _ = state.storage.event_bus().notify_sandbox_ops().await;
    }
    Ok(Json(serde_json::json!({
        "dry_run": req.dry_run,
        "total_items": items.len(),
        "items": items,
    })))
}
