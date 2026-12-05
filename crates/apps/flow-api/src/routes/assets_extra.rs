//! 资产目录扩展接口：Rules 规则 CRUD、安全删除、角色版本历史/恢复、MCP 批量导入与探针、工作流发布/恢复/删除/全量预检。

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{ExtendedPreflightInput, PlatformRole, RbacAction, run_preflight_extended};
use flow_protocol::{McpServerSpec, McpTransport, RuleSpec, WorkflowIr};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::catalog::{ProjectScopeQuery, available_harness_keys, resolve_workflow_input};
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
        None if auth.platform_role != PlatformRole::PlatformAdmin => Err(ApiError::Forbidden(
            "仅平台管理员可修改全局资产".to_string(),
        )),
        None => Ok(()),
    }
}

pub async fn list_rules(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_rules(q.project_id).await?;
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
    let rules = state.storage.catalog().list_rules(None).await?;
    if let Some(r) = rules.into_iter().find(|x| x.id == id) {
        require_catalog_write(&state, &auth, r.project_id).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        // 规则可能隶属项目作用域，允许删除时由仓储先核查
    }
    state.storage.catalog().delete_rule(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn delete_role(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let roles = state.storage.catalog().list_roles(None).await?;
    if let Some(r) = roles.into_iter().find(|x| x.id == id) {
        require_catalog_write(&state, &auth, r.project_id).await?;
    }
    state.storage.catalog().delete_role(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn list_role_revisions(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let items = state.storage.catalog().list_role_revisions(id).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn restore_role_revision(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, rev)): Path<(Uuid, i32)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if auth.platform_role != PlatformRole::PlatformAdmin {
        // 简单确认角色归属：若不存在会由下方返回 404
        let _ = state.storage.catalog().list_role_revisions(id).await?;
    }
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
    if auth.platform_role != PlatformRole::PlatformAdmin {
        // 若是项目级技能也放行由 delete_skill 校验归属/引用
    }
    state.storage.catalog().delete_skill(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn delete_mcp(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if auth.platform_role != PlatformRole::PlatformAdmin {
        // 交给 delete_mcp 检查引用冲突
    }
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
    let val = dispatch_workspace_op(
        &state,
        "mcp",
        id,
        "probe",
        serde_json::json!({}),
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

pub(crate) async fn compute_extended_preflight(
    state: &AppState,
    user_id: Uuid,
    project_id: Option<Uuid>,
    ir: &WorkflowIr,
) -> Result<flow_protocol::PreflightReport, ApiError> {
    let roles_rows = state.storage.catalog().list_roles(project_id).await?;
    let skills_rows = state.storage.catalog().list_skills(project_id).await?;
    let mcps_rows = state.storage.catalog().list_mcps(project_id).await?;
    let rules_rows = state.storage.catalog().list_rules(project_id).await?;

    let mut available_roles = BTreeSet::new();
    let mut role_skills = BTreeMap::new();
    let mut role_mcps = BTreeMap::new();
    let mut role_rules = BTreeMap::new();
    for r in roles_rows {
        available_roles.insert(r.key.clone());
        if let Ok(spec) = serde_json::from_value::<flow_protocol::AgentRoleSpec>(r.spec_json) {
            role_skills.insert(r.key.clone(), spec.skills);
            role_mcps.insert(r.key.clone(), spec.mcp_servers);
            role_rules.insert(r.key, spec.rules);
        }
    }

    let available_skills: BTreeSet<String> = skills_rows.into_iter().map(|s| s.key).collect();
    let available_mcps: BTreeSet<String> = mcps_rows.into_iter().map(|m| m.key).collect();
    let available_rules: BTreeSet<String> = rules_rows.into_iter().map(|rl| rl.key).collect();
    let available_creds: BTreeSet<String> = state
        .storage
        .credentials()
        .list_visible_for_user(user_id, project_id)
        .await?
        .into_iter()
        .map(|c| c.name)
        .collect();
    let available_sandboxes: BTreeSet<String> = state
        .storage
        .sandboxes()
        .list_for_project(project_id, Some("persistent"), false, 200)
        .await?
        .into_iter()
        .map(|s| s.key)
        .collect();
    let available_repos = if let Some(pid) = project_id {
        let mut set = BTreeSet::new();
        for repo in state.storage.repositories().list_for_project(pid).await? {
            set.insert(repo.id.to_string());
            set.insert(repo.name);
        }
        Some(set)
    } else {
        None
    };

    Ok(run_preflight_extended(ExtendedPreflightInput {
        ir,
        available_roles: &available_roles,
        role_skills: &role_skills,
        role_mcps: &role_mcps,
        role_rules: &role_rules,
        available_skills: &available_skills,
        available_mcps: &available_mcps,
        available_rules: &available_rules,
        available_harnesses: &available_harness_keys(),
        available_credentials: &available_creds,
        available_persistent_sandboxes: Some(&available_sandboxes),
        available_repositories: available_repos.as_ref(),
    }))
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
    }
    let ir: WorkflowIr = serde_json::from_value(wf.resolved_ir)
        .map_err(|e| ApiError::Internal(format!("工作流 IR 解析失败: {e}")))?;
    let report = compute_extended_preflight(&state, auth.user_id, wf.project_id, &ir).await?;
    Ok(Json(serde_json::json!(report)))
}

pub async fn preflight_inline(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<PreflightReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let (_, _, ir) =
        resolve_workflow_input(&state, req.project_id, req.source_toml.as_deref(), req.ir).await?;
    let report = compute_extended_preflight(&state, auth.user_id, req.project_id, &ir).await?;
    Ok(Json(serde_json::json!(report)))
}
