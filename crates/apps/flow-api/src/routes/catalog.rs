#![deny(warnings)]
//! 资产目录接口：Harness、Role、Skill 与 MCP Server（工作流编排见 workflows.rs）。

use axum::Json;
use axum::extract::{Query, State};
use flow_domain::{
    RbacAction, allow_private_http_from_env, is_sensitive_field_name, mask_secret_preview,
    validate_outbound_url_static,
};
use flow_protocol::{AgentRoleSpec, McpServerSpec, McpTransport, SkillSpec};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

pub use flow_protocol::{SUPPORTED_HARNESSES, supported_harness_keys as available_harness_keys};

#[derive(Deserialize)]
pub struct ProjectScopeQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct SaveRoleReq {
    pub project_id: Option<Uuid>,
    pub spec: AgentRoleSpec,
}

#[derive(Deserialize)]
pub struct SaveSkillReq {
    pub project_id: Option<Uuid>,
    pub spec: SkillSpec,
}

#[derive(Deserialize)]
pub struct SaveMcpReq {
    pub project_id: Option<Uuid>,
    pub spec: McpServerSpec,
}

/// 校验 MCP Server 传输配置安全红线：
/// - `Stdio` 可直接在执行机拉起本地进程，仅限平台管理员注册；
/// - `StreamableHttp` 对非管理员执行静态 SSRF 校验，拦截私网/回环/元数据地址。
pub(crate) fn validate_mcp_transport_policy(
    auth: &AuthUser,
    transport: &McpTransport,
) -> Result<(), ApiError> {
    let is_admin = crate::authz::require_platform_admin(auth).is_ok();
    match transport {
        McpTransport::Stdio { command, .. } => {
            if !is_admin {
                return Err(ApiError::Forbidden(
                    "仅平台管理员可注册或修改 Stdio 类型 MCP 服务".to_string(),
                ));
            }
            if command.trim().is_empty() {
                return Err(ApiError::BadRequest(
                    "Stdio MCP 的 command 不能为空".to_string(),
                ));
            }
        }
        McpTransport::StreamableHttp { url, .. } => {
            if !is_admin {
                validate_outbound_url_static(url, allow_private_http_from_env())
                    .map_err(ApiError::BadRequest)?;
            } else if url.trim().is_empty() {
                return Err(ApiError::BadRequest("HTTP MCP 的 url 不能为空".to_string()));
            }
        }
    }
    Ok(())
}

/// 返回 MCP 列表前脱敏 `env` 与 `headers` 中的敏感字段值，避免密钥明文回显给低权限只读成员。
fn redact_mcp_spec_json(spec: &mut serde_json::Value) {
    for section in ["env", "headers"] {
        if let Some(obj) = spec.get_mut(section).and_then(|v| v.as_object_mut()) {
            for (k, v) in obj.iter_mut() {
                if is_sensitive_field_name(k)
                    && let Some(raw) = v.as_str()
                {
                    *v = serde_json::Value::String(mask_secret_preview(raw));
                }
            }
        }
    }
}

pub async fn list_harnesses(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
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
    }
    let mut catalog = flow_domain::builtin_executor_catalog();
    if let Ok(cfgs) = state
        .storage
        .executor_configs()
        .list_visible_for_user(auth.user_id, effective_pid)
        .await
    {
        crate::routes::executor_configs::merge_configs_into_catalog(&mut catalog, &cfgs);
    }
    let items: Vec<_> = catalog
        .into_iter()
        .map(|d| {
            let in_process = matches!(d.kind.as_str(), "native" | "mock");
            serde_json::json!({
                "id": d.id,
                "display_name": d.display_name,
                "in_process": in_process,
                "kind": d.kind,
                "description": d.description,
                "default_effort": d.default_effort,
                "effort_levels": d.effort_levels,
                "models": d.models,
                "supports_streaming": d.supports_streaming,
                "supports_mcp": d.supports_mcp,
                "supports_hooks": d.supports_hooks,
                "supports_effort": d.supports_effort,
                "supports_resume": d.supports_resume,
                "supports_readonly": d.supports_readonly,
                "supports_tool_policy": d.supports_tool_policy,
                "required_env_keys": d.required_env_keys,
                "api_protocol": d.api_protocol,
                "base_url": d.base_url,
                "has_api_key": d.has_api_key,
                "default_model": d.default_model,
                "config_scope": d.config_scope,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
pub struct ProbeHarnessReq {
    pub harness_id: String,
    #[serde(default)]
    pub sandbox_id: Option<Uuid>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

/// 通过执行面 Worker 探测目标 Harness 在宿主机或指定沙箱容器内是否已安装及版本信息。
pub async fn probe_harness(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ProbeHarnessReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let harness_id = req.harness_id.trim().to_string();
    if harness_id.is_empty() || harness_id.len() > 64 {
        return Err(ApiError::BadRequest(
            "harness_id 不能为空且长度不得超过 64".to_string(),
        ));
    }
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    if let Some(sid) = req.sandbox_id {
        let sbx = state
            .storage
            .sandboxes()
            .get_by_id(sid)
            .await?
            .ok_or_else(|| ApiError::NotFound("目标沙箱不存在".to_string()))?;
        if let Some(pid) = sbx.project_id {
            require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
        } else {
            crate::authz::require_platform_admin(&auth)?;
        }
    }
    let val = crate::routes::workspace::dispatch_workspace_op(
        &state,
        "harness",
        req.sandbox_id.unwrap_or_else(Uuid::nil),
        "probe",
        serde_json::json!({
            "harness_id": harness_id,
            "sandbox_id": req.sandbox_id,
        }),
        Some(auth.user_id),
        15,
    )
    .await?;
    Ok(Json(val))
}

pub async fn list_roles(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_roles(effective_pid).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_role(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveRoleReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None => crate::authz::require_platform_admin(&auth)?,
    }
    let row = state
        .storage
        .catalog()
        .upsert_role(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn list_skills(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_skills(effective_pid).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_skill(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveSkillReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None => crate::authz::require_platform_admin(&auth)?,
    }
    let row = state
        .storage
        .catalog()
        .upsert_skill(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn list_mcps(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let mut items = state.storage.catalog().list_mcps(effective_pid).await?;
    for row in &mut items {
        redact_mcp_spec_json(&mut row.spec_json);
    }
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_mcp(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveMcpReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match req.project_id {
        Some(pid) => {
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?
        }
        None => crate::authz::require_platform_admin(&auth)?,
    }
    validate_mcp_transport_policy(&auth, &req.spec.transport)?;
    let mut row = state
        .storage
        .catalog()
        .upsert_mcp(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    redact_mcp_spec_json(&mut row.spec_json);
    Ok(Json(serde_json::json!(row)))
}

// 工作流编排域独立成模块；以下 re-export 保持既有引用路径稳定。
pub use super::workflows::{
    CloneWorkflowReq, SaveWorkflowReq, SetWorkflowEndpointReq, ValidateWorkflowReq,
    resolve_workflow_input,
};
