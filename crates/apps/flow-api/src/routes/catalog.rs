#![deny(warnings)]
//! 资产目录与工作流编排接口（Harness、Role、Skill、MCP 与 TOML/IR 双向编排）。

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{
    PlatformRole, RbacAction, merge_workflow_inheritance, parse_toml_document,
    run_preflight_with_sandboxes, to_toml_pretty, validate_workflow_ir,
};
use flow_protocol::{AgentRoleSpec, McpServerSpec, SkillSpec, WorkflowIr, WorkflowTomlDocument};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

pub const SUPPORTED_HARNESSES: &[(&str, &str, bool)] = &[
    ("zhuye", "ZhuYe 原生引擎", true),
    ("mock", "离线 Mock Harness", true),
    ("claude-code", "Claude Code CLI", false),
    ("codex", "Codex CLI", false),
    ("cursor", "Cursor Agent CLI", false),
    ("opencode", "OpenCode CLI", false),
    ("codebuddy", "CodeBuddy CLI", false),
    ("kimi-code", "Kimi Code CLI", false),
    ("deepseek", "DeepSeek CLI", false),
    ("pi", "Pi Coding Agent CLI", false),
    ("antigravity", "Antigravity CLI", false),
    ("zcode", "ZCode CLI", false),
];

pub fn available_harness_keys() -> BTreeSet<String> {
    SUPPORTED_HARNESSES
        .iter()
        .map(|(k, _, _)| (*k).to_string())
        .collect()
}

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

#[derive(Deserialize)]
pub struct SaveWorkflowReq {
    pub project_id: Option<Uuid>,
    pub source_toml: Option<String>,
    pub ir: Option<WorkflowIr>,
    #[serde(default)]
    pub publish: bool,
    #[serde(default)]
    pub is_blueprint: bool,
}

#[derive(Deserialize)]
pub struct ValidateWorkflowReq {
    pub project_id: Option<Uuid>,
    pub source_toml: Option<String>,
    pub ir: Option<WorkflowIr>,
}

#[derive(Deserialize)]
pub struct CloneWorkflowReq {
    pub target_project_id: Uuid,
    pub key: Option<String>,
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub as_extends: bool,
}

fn default_true() -> bool {
    true
}

pub async fn resolve_workflow_input(
    state: &AppState,
    project_id: Option<Uuid>,
    source_toml: Option<&str>,
    ir: Option<WorkflowIr>,
) -> Result<(String, Option<String>, WorkflowIr), ApiError> {
    if let Some(raw) = source_toml.filter(|s| !s.trim().is_empty()) {
        let mut cur_doc = parse_toml_document(raw)?;
        let mut deltas = Vec::new();
        let mut seen = BTreeSet::new();
        let mut top_extends = None;

        let mut base_ir = loop {
            match cur_doc {
                WorkflowTomlDocument::Full(full) => break full,
                WorkflowTomlDocument::Delta(delta) => {
                    if top_extends.is_none() {
                        top_extends = Some(delta.extends.clone());
                    }
                    if !seen.insert(delta.extends.clone()) {
                        return Err(ApiError::BadRequest(format!(
                            "检测到工作流循环继承: {}",
                            delta.extends
                        )));
                    }
                    let parent = state
                        .storage
                        .workflows()
                        .get_by_key(project_id, &delta.extends)
                        .await?
                        .ok_or_else(|| {
                            ApiError::BadRequest(format!("找不到父蓝图 `{}`", delta.extends))
                        })?;
                    let parent_key = delta.extends.clone();
                    deltas.push(delta);
                    if !parent.source_toml.trim().is_empty() {
                        cur_doc = parse_toml_document(&parent.source_toml)?;
                    } else {
                        let parsed: WorkflowIr = serde_json::from_value(parent.resolved_ir)
                            .map_err(|e| {
                                ApiError::Internal(format!("父蓝图 `{parent_key}` IR 无效: {e}"))
                            })?;
                        break parsed;
                    }
                }
            }
        };
        for d in deltas.into_iter().rev() {
            base_ir = merge_workflow_inheritance(&base_ir, &d);
        }
        validate_workflow_ir(&base_ir).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        return Ok((raw.to_string(), top_extends, base_ir));
    }

    if let Some(ir_val) = ir {
        validate_workflow_ir(&ir_val).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        let pretty = to_toml_pretty(&ir_val)?;
        let ext = ir_val.extends.clone();
        return Ok((pretty, ext, ir_val));
    }

    Err(ApiError::BadRequest(
        "必须提供 source_toml 或 ir".to_string(),
    ))
}

pub async fn list_harnesses(_auth: AuthUser) -> Json<serde_json::Value> {
    let items: Vec<_> = SUPPORTED_HARNESSES
        .iter()
        .map(|(id, name, in_proc)| {
            serde_json::json!({
                "id": id,
                "display_name": name,
                "in_process": in_proc,
            })
        })
        .collect();
    Json(serde_json::json!({ "items": items }))
}

pub async fn list_roles(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_roles(q.project_id).await?;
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
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局角色".to_string()));
        }
        None => {}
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
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_skills(q.project_id).await?;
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
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局技能".to_string()));
        }
        None => {}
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
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state.storage.catalog().list_mcps(q.project_id).await?;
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
        None if auth.platform_role != PlatformRole::PlatformAdmin => {
            return Err(ApiError::Forbidden("仅管理员可编辑全局 MCP".to_string()));
        }
        None => {}
    }
    let row = state
        .storage
        .catalog()
        .upsert_mcp(req.project_id, &req.spec, req.project_id.is_none())
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn list_workflows(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state
        .storage
        .workflows()
        .list_for_project(q.project_id, true)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn save_workflow(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveWorkflowReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "仅平台管理员可保存全局蓝图".to_string(),
        ));
    }

    let (source_toml, extends_ref, resolved_ir) =
        resolve_workflow_input(&state, req.project_id, req.source_toml.as_deref(), req.ir).await?;

    let row = state
        .storage
        .workflows()
        .upsert_workflow(
            req.project_id,
            req.is_blueprint || req.project_id.is_none(),
            extends_ref.as_deref(),
            &source_toml,
            &resolved_ir,
            Some(auth.user_id),
            req.publish,
        )
        .await?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            req.project_id,
            "workflow.saved",
            "workflow",
            &row.id.to_string(),
            serde_json::json!({ "key": row.key, "revision": row.current_revision, "publish": req.publish }),
        )
        .await;
    Ok(Json(serde_json::json!(row)))
}

pub async fn get_workflow(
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
    let revisions = state.storage.workflows().list_revisions(wf.id).await?;
    Ok(Json(serde_json::json!({
        "workflow": wf,
        "revisions": revisions,
    })))
}

pub async fn validate_workflow(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ValidateWorkflowReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let (source_toml, extends_ref, ir) =
        resolve_workflow_input(&state, req.project_id, req.source_toml.as_deref(), req.ir).await?;
    let canonical_toml = to_toml_pretty(&ir)?;

    let role_keys: BTreeSet<String> = state
        .storage
        .catalog()
        .list_roles(req.project_id)
        .await?
        .into_iter()
        .map(|r| r.key)
        .collect();
    let cred_keys: BTreeSet<String> = state
        .storage
        .credentials()
        .list_visible_for_user(auth.user_id, req.project_id)
        .await?
        .into_iter()
        .map(|c| c.name)
        .collect();
    let sandbox_keys: BTreeSet<String> = state
        .storage
        .sandboxes()
        .list_for_project(req.project_id, Some("persistent"), false, 200)
        .await?
        .into_iter()
        .map(|s| s.key)
        .collect();
    let preflight = run_preflight_with_sandboxes(
        &ir,
        &role_keys,
        &available_harness_keys(),
        &cred_keys,
        Some(&sandbox_keys),
    );

    Ok(Json(serde_json::json!({
        "valid": true,
        "extends_ref": extends_ref,
        "source_toml": source_toml,
        "canonical_toml": canonical_toml,
        "resolved_ir": ir,
        "preflight": preflight,
    })))
}

pub async fn clone_workflow(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<CloneWorkflowReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        req.target_project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let src = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("源工作流不存在".to_string()))?;

    let new_key = req
        .key
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{}-custom", src.key));
    let new_name = req
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{} (派生)", src.name));

    let (source_toml, extends_ref, resolved_ir) = if req.as_extends {
        let delta_toml = format!(
            "schema_version = \"v1\"\nkey = {new_key:?}\nname = {new_name:?}\nextends = {:?}\n",
            src.key
        );
        resolve_workflow_input(&state, Some(req.target_project_id), Some(&delta_toml), None).await?
    } else {
        let mut ir: WorkflowIr = serde_json::from_value(src.resolved_ir)
            .map_err(|e| ApiError::Internal(format!("源工作流 IR 损坏: {e}")))?;
        ir.key = new_key;
        ir.name = new_name;
        ir.extends = None;
        resolve_workflow_input(&state, Some(req.target_project_id), None, Some(ir)).await?
    };

    let saved = state
        .storage
        .workflows()
        .upsert_workflow(
            Some(req.target_project_id),
            false,
            extends_ref.as_deref(),
            &source_toml,
            &resolved_ir,
            Some(auth.user_id),
            false,
        )
        .await?;
    Ok(Json(serde_json::json!(saved)))
}
