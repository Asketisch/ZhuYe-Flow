#![deny(warnings)]
//! 常驻沙盒与即用即销毁沙盒控制面管理接口（`flow-api` 仅经 PG 与 Worker 异步协调，严禁依赖执行面）。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, validate_sandbox_spec};
use flow_protocol::{SandboxDriver, SandboxMode, SandboxSpec, SandboxStatus};
use flow_storage::NewSandboxParams;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListSandboxesQuery {
    pub project_id: Option<Uuid>,
    pub mode: Option<String>,
    #[serde(default)]
    pub include_destroyed: bool,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct CreateSandboxReq {
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    #[serde(default = "default_auto_driver")]
    pub driver: String,
    pub image: Option<String>,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub isolated_workspace: bool,
    #[serde(default)]
    pub init_commands: Vec<String>,
    pub cpu_limit: Option<String>,
    pub memory_mb: Option<u64>,
}

fn default_auto_driver() -> String {
    "auto".to_string()
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub async fn list_sandboxes(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListSandboxesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let limit = q.limit.unwrap_or(100).clamp(1, 200);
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
    } else if crate::authz::require_platform_admin(&auth).is_err() {
        let projects = state
            .storage
            .projects()
            .list_for_user(auth.user_id, false)
            .await?;
        let mut items = Vec::new();
        for p in projects {
            let mut sub = state
                .storage
                .sandboxes()
                .list_for_project(
                    Some(p.id),
                    q.mode.as_deref(),
                    q.include_destroyed,
                    limit.min(50),
                )
                .await?;
            items.append(&mut sub);
        }
        return Ok(Json(serde_json::json!({ "items": items })));
    }

    let items = state
        .storage
        .sandboxes()
        .list_for_project(effective_pid, q.mode.as_deref(), q.include_destroyed, limit)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_persistent_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateSandboxReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let key = req.key.trim();
    if !is_valid_key(key) || req.name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "常驻沙盒 key（仅允许字母/数字/-/_）与 name 不能为空".to_string(),
        ));
    }
    if SandboxDriver::parse(&req.driver).is_none() {
        return Err(ApiError::BadRequest(format!(
            "不支持的沙盒驱动 `{}`（支持 auto / os_sandbox / docker / cow / passthrough）",
            req.driver
        )));
    }
    if req.memory_mb == Some(0) {
        return Err(ApiError::BadRequest("memory_mb 必须大于 0".to_string()));
    }

    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }

    let spec = SandboxSpec {
        mode: SandboxMode::Persistent,
        driver: req.driver.trim().to_string(),
        sandbox_ref: Some(key.to_string()),
        image: req
            .image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        allowed_domains: req.allowed_domains,
        isolated_workspace: req.isolated_workspace,
        init_commands: req.init_commands,
        cpu_limit: req.cpu_limit,
        memory_mb: req.memory_mb,
        ..Default::default()
    };
    // 严格校验镜像名、出口白名单域名与资源配额，防止未校验配置直接落库交给 Worker 拉起容器。
    validate_sandbox_spec(&spec, false).map_err(ApiError::BadRequest)?;

    let row = state
        .storage
        .sandboxes()
        .create_sandbox(NewSandboxParams {
            project_id: req.project_id,
            key: key.to_string(),
            name: req.name.trim().to_string(),
            mode: SandboxMode::Persistent,
            driver: spec.driver.clone(),
            image: spec.image.clone(),
            workspace_path: None,
            container_name: None,
            source_sandbox_id: None,
            bound_run_id: None,
            spec,
            created_by: Some(auth.user_id),
        })
        .await?;

    let _ = state.storage.event_bus().notify_sandbox_ops().await;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            req.project_id,
            "sandbox.created",
            "sandbox",
            &row.id.to_string(),
            serde_json::json!({ "key": row.key, "mode": "persistent", "driver": row.driver }),
        )
        .await;

    Ok(Json(serde_json::json!(row)))
}

pub(crate) async fn load_authorized_sandbox(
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
        .ok_or_else(|| ApiError::NotFound("沙盒实例不存在".to_string()))?;
    if let Some(pid) = row.project_id {
        require_project_permission(state, auth, pid, action).await?;
    } else {
        crate::authz::require_platform_admin(auth)?;
    }
    Ok(row)
}

pub async fn get_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = load_authorized_sandbox(&state, &auth, id, RbacAction::ReadProject).await?;
    Ok(Json(serde_json::json!(row)))
}

async fn request_sandbox_transition(
    state: &AppState,
    auth: &AuthUser,
    id: Uuid,
    action: RbacAction,
    target: SandboxStatus,
    audit_action: &str,
    persistent_only: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = load_authorized_sandbox(state, auth, id, action).await?;
    if persistent_only && existing.mode != "persistent" {
        return Err(ApiError::BadRequest(
            "仅常驻沙盒支持启动、停止或重置操作".to_string(),
        ));
    }
    if existing.status == "destroyed" {
        return Err(ApiError::BadRequest("该沙盒已销毁".to_string()));
    }
    let updated = state
        .storage
        .sandboxes()
        .request_status(id, target)
        .await?
        .ok_or_else(|| ApiError::Conflict("沙盒当前正在执行任务，无法变更状态".to_string()))?;

    let _ = state.storage.event_bus().notify_sandbox_ops().await;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            updated.project_id,
            audit_action,
            "sandbox",
            &updated.id.to_string(),
            serde_json::json!({ "key": updated.key, "status": updated.status }),
        )
        .await;

    Ok(Json(serde_json::json!(updated)))
}

pub async fn start_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    request_sandbox_transition(
        &state,
        &auth,
        id,
        RbacAction::TriggerAndOperateRun,
        SandboxStatus::Provisioning,
        "sandbox.start_requested",
        true,
    )
    .await
}

pub async fn stop_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    request_sandbox_transition(
        &state,
        &auth,
        id,
        RbacAction::TriggerAndOperateRun,
        SandboxStatus::StopRequested,
        "sandbox.stop_requested",
        true,
    )
    .await
}

pub async fn reset_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    request_sandbox_transition(
        &state,
        &auth,
        id,
        RbacAction::EditWorkflowAndCatalog,
        SandboxStatus::ResetRequested,
        "sandbox.reset_requested",
        true,
    )
    .await
}

pub async fn delete_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    request_sandbox_transition(
        &state,
        &auth,
        id,
        RbacAction::EditWorkflowAndCatalog,
        SandboxStatus::DestroyRequested,
        "sandbox.destroy_requested",
        false,
    )
    .await
}
