//! 资产目录扩展接口：Rules 规则 CRUD、安全删除、角色版本历史/恢复、MCP 批量导入与探针、工作流发布/恢复/删除/全量预检。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use flow_protocol::{McpServerSpec, McpTransport, RuleSpec, WorkflowIr};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::catalog::{
    ProjectScopeQuery, resolve_workflow_input, validate_mcp_transport_policy,
};
use crate::routes::workspace::dispatch_workspace_op;

#[derive(Deserialize)]
pub struct SaveRuleReq {
    pub project_id: Option<Uuid>,
    pub spec: RuleSpec,
}

#[derive(Deserialize)]
pub struct ImportMcpsReq {
    pub project_id: Option<Uuid>,
    #[serde(alias = "mcpServers")]
    pub mcp_servers: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
pub struct PreflightReq {
    pub project_id: Option<Uuid>,
    pub source_toml: Option<String>,
    pub ir: Option<WorkflowIr>,
}

async fn require_catalog_write(
    state: &AppState,
    auth: &AuthUser,
    project_id: Option<Uuid>,
) -> Result<(), ApiError> {
    match project_id {
        Some(pid) => {
            require_project_permission(state, auth, pid, RbacAction::EditWorkflowAndCatalog).await
        }
        None => crate::authz::require_platform_admin(auth),
    }
}

pub async fn list_rules(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_rules(effective_pid).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn upsert_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveRuleReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_catalog_write(&state, &auth, req.project_id).await?;
    if req.spec.key.trim().is_empty() || req.spec.name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "规则 key 和 name 不能为空".to_string(),
        ));
    }
    let row = state
        .storage
        .catalog()
        .upsert_rule(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn delete_rule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let rule = state
        .storage
        .catalog()
        .get_rule_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("规则不存在".to_string()))?;
    require_catalog_write(&state, &auth, rule.project_id).await?;
    state.storage.catalog().delete_rule(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn delete_role(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let role = state
        .storage
        .catalog()
        .get_role_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("角色不存在".to_string()))?;
    require_catalog_write(&state, &auth, role.project_id).await?;
    state.storage.catalog().delete_role(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn list_role_revisions(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let role = state
        .storage
        .catalog()
        .get_role_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("角色不存在".to_string()))?;
    if let Some(pid) = role.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else if !role.is_builtin {
        crate::authz::require_platform_admin(&auth)?;
    }
    let items = state.storage.catalog().list_role_revisions(id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn restore_role_revision(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, rev)): Path<(Uuid, i32)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let role = state
        .storage
        .catalog()
        .get_role_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("角色不存在".to_string()))?;
    require_catalog_write(&state, &auth, role.project_id).await?;
    let updated = state
        .storage
        .catalog()
        .restore_role_revision(id, rev, Some(auth.user_id))
        .await?;
    Ok(Json(serde_json::json!(updated)))
}

pub async fn delete_skill(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let skill = state
        .storage
        .catalog()
        .get_skill_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("技能不存在".to_string()))?;
    require_catalog_write(&state, &auth, skill.project_id).await?;
    state.storage.catalog().delete_skill(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn delete_mcp(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mcp = state
        .storage
        .catalog()
        .get_mcp_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("MCP 服务不存在".to_string()))?;
    require_catalog_write(&state, &auth, mcp.project_id).await?;
    state.storage.catalog().delete_mcp(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// 批量导入标准 `{"mcpServers": { ... }}` JSON 配置至 MCP 目录。
pub async fn import_mcps(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ImportMcpsReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_catalog_write(&state, &auth, req.project_id).await?;
    if req.mcp_servers.is_empty() {
        return Err(ApiError::BadRequest("mcp_servers 不能为空".to_string()));
    }
    let mut imported = Vec::new();
    for (key, val) in req.mcp_servers {
        let name = val
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&key)
            .to_string();
        let transport = if let Some(url) = val.get("url").and_then(|v| v.as_str()) {
            let headers: BTreeMap<String, String> = val
                .get("headers")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            McpTransport::StreamableHttp {
                url: url.to_string(),
                headers,
            }
        } else if let Some(command) = val.get("command").and_then(|v| v.as_str()) {
            let args: Vec<String> = val
                .get("args")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let env: BTreeMap<String, String> = val
                .get("env")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            McpTransport::Stdio {
                command: command.to_string(),
                args,
                env,
            }
        } else {
            return Err(ApiError::BadRequest(format!(
                "MCP `{key}` 缺少 command 或 url 字段"
            )));
        };

        validate_mcp_transport_policy(&auth, &transport)?;
        let spec = McpServerSpec {
            key,
            name,
            transport,
        };
        let row = state
            .storage
            .catalog()
            .upsert_mcp(req.project_id, &spec, req.project_id.is_none())
            .await?;
        imported.push(row);
    }
    Ok(Json(serde_json::json!({ "imported": imported })))
}

/// 通过执行面 Worker 对 MCP Server 发起 `initialize + tools/list` 探针检查。
pub async fn probe_mcp(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mcp = state
        .storage
        .catalog()
        .get_mcp_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("MCP 服务不存在".to_string()))?;
    require_catalog_write(&state, &auth, mcp.project_id).await?;
    let val = dispatch_workspace_op(
        &state,
        "mcp",
        id,
        "probe",
        serde_json::json!({ "project_id": mcp.project_id }),
        Some(auth.user_id),
        20,
    )
    .await?;
    Ok(Json(val))
}

pub async fn publish_workflow(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    require_catalog_write(&state, &auth, wf.project_id).await?;
    let published = state.storage.workflows().publish_workflow(id).await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            wf.project_id,
            "workflow.published",
            "workflow",
            &id.to_string(),
            serde_json::json!({ "revision": published.published_revision }),
        )
        .await;
    Ok(Json(serde_json::json!(published)))
}

pub async fn restore_workflow_revision(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, rev)): Path<(Uuid, i32)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    require_catalog_write(&state, &auth, wf.project_id).await?;
    let restored = state
        .storage
        .workflows()
        .restore_revision(id, rev, Some(auth.user_id))
        .await?;
    Ok(Json(serde_json::json!(restored)))
}

pub async fn delete_workflow(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    require_catalog_write(&state, &auth, wf.project_id).await?;
    state.storage.workflows().delete_workflow(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn preflight_workflow_by_id(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else if wf.published_revision.is_none() {
        crate::authz::require_platform_admin(&auth)?;
    }
    let ir: WorkflowIr = serde_json::from_value(wf.resolved_ir)
        .map_err(|e| ApiError::Internal(format!("工作流 IR 解析失败: {e}")))?;
    let report = flow_storage::run_launch::extended_preflight(
        &state.storage,
        Some(auth.user_id),
        wf.project_id,
        &ir,
        &flow_protocol::supported_harness_keys(),
    )
    .await?;
    Ok(Json(serde_json::json!(report)))
}

pub async fn preflight_inline(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<PreflightReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_project_or_admin(&state, &auth, req.project_id, RbacAction::ReadProject)
        .await?;
    let (_, _, ir) =
        resolve_workflow_input(&state, req.project_id, req.source_toml.as_deref(), req.ir).await?;
    let report = flow_storage::run_launch::extended_preflight(
        &state.storage,
        Some(auth.user_id),
        req.project_id,
        &ir,
        &flow_protocol::supported_harness_keys(),
    )
    .await?;
    Ok(Json(serde_json::json!(report)))
}
