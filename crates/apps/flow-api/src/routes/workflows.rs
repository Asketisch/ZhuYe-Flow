#![deny(warnings)]
//! 工作流编排接口：保存/校验/克隆/命名端点与 TOML、IR 输入解析。

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, run_preflight_with_sandboxes, to_toml_pretty, validate_workflow_ir};
use flow_protocol::WorkflowIr;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::catalog::{ProjectScopeQuery, available_harness_keys};

fn default_true() -> bool {
    true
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
    /// 并发编辑乐观锁基线：提供时与库内 `updated_at` 比对，落后即 409。
    /// 缺省（null）保持旧行为，兼容无并发编辑场景的调用方。
    #[serde(default)]
    pub expected_updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 命名运行端点绑定请求：`None` 表示解绑。
#[derive(Deserialize)]
pub struct SetWorkflowEndpointReq {
    /// 端点名：小写字母/数字/连字符，2–64 位。
    pub endpoint_name: Option<String>,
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

pub async fn resolve_workflow_input(
    state: &AppState,
    project_id: Option<Uuid>,
    source_toml: Option<&str>,
    ir: Option<WorkflowIr>,
) -> Result<(String, Option<String>, WorkflowIr), ApiError> {
    if let Some(raw) = source_toml.filter(|s| !s.trim().is_empty()) {
        // 链回溯/循环检测/合并的唯一实现在 flow_domain::ChainResolver。
        let mut resolver = flow_domain::ChainResolver::new(raw)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
        let mut parents = std::collections::BTreeMap::new();
        let base_ir = loop {
            match resolver
                .advance(&parents)
                .map_err(|e| ApiError::BadRequest(e.to_string()))?
            {
                flow_domain::ChainStep::Done(ir_val, _) => break ir_val,
                flow_domain::ChainStep::NeedParent(key) => {
                    let parent = state
                        .storage
                        .workflows()
                        .get_by_key(project_id, &key)
                        .await?
                        .ok_or_else(|| ApiError::BadRequest(format!("找不到父蓝图 `{key}`")))?;
                    let parsed = if parent.source_toml.trim().is_empty() {
                        Some(
                            serde_json::from_value::<WorkflowIr>(parent.resolved_ir.clone())
                                .map_err(|e| {
                                    ApiError::Internal(format!("父蓝图 `{key}` IR 无效: {e}"))
                                })?,
                        )
                    } else {
                        None
                    };
                    parents.insert(
                        key,
                        flow_domain::ParentWorkflowSource {
                            source_toml: parent.source_toml,
                            resolved_ir: parsed,
                        },
                    );
                }
            }
        };
        let (merged_ir, extends_key) = resolver
            .finish(*base_ir)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
        validate_workflow_ir(&merged_ir).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        return Ok((
            raw.to_string(),
            extends_key.or_else(|| top_extends_of(raw)),
            merged_ir,
        ));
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

/// 从根 TOML 提取顶层 extends 引用（仅作记录用，解析失败返回 None）。
fn top_extends_of(raw: &str) -> Option<String> {
    match flow_domain::parse_toml_document(raw) {
        Ok(flow_protocol::WorkflowTomlDocument::Delta(d)) => Some(d.extends),
        _ => None,
    }
}

pub async fn list_workflows(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ProjectScopeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else if let Some(bound_pid) = auth.token_project_id {
        require_project_permission(&state, &auth, bound_pid, RbacAction::ReadProject).await?;
        let items = state
            .storage
            .workflows()
            .list_for_project(Some(bound_pid), true)
            .await?;
        return Ok(Json(serde_json::json!({ "items": items })));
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
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }

    let (source_toml, extends_ref, resolved_ir) =
        resolve_workflow_input(&state, req.project_id, req.source_toml.as_deref(), req.ir).await?;

    // 并发编辑冲突检测（乐观锁）：upsert 按定位键查找现有行，基线落后即拒绝。
    // 冲突响应携带当前 updated_at，供前端提示"他人已修改，请刷新比对"。
    let existing = state
        .storage
        .workflows()
        .get_by_key(req.project_id, resolved_ir.key.as_str())
        .await?;
    if let (Some(row), Some(baseline)) = (&existing, req.expected_updated_at)
        && row.updated_at > baseline
    {
        return Err(ApiError::Conflict(format!(
            "工作流已被他人修改，请刷新后重试（基线 {baseline}，当前 {}）",
            row.updated_at
        )));
    }

    // 仅平台管理员可将工作流标记为跨项目可见蓝图，防项目维护者向其它租户泄露私有编排。
    let is_blueprint = req.project_id.is_none()
        || (req.is_blueprint && crate::authz::require_platform_admin(&auth).is_ok());

    let row = state
        .storage
        .workflows()
        .upsert_workflow(
            req.project_id,
            is_blueprint,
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
    } else if wf.published_revision.is_none() {
        crate::authz::require_platform_admin(&auth)?;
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
    // 修复原因：克隆前必须校验源工作流读权限，防止跨租户窃取私有编排。
    if let Some(src_pid) = src.project_id {
        if !src.is_blueprint {
            require_project_permission(&state, &auth, src_pid, RbacAction::ReadProject).await?;
        }
    } else if src.published_revision.is_none() && !src.is_blueprint {
        crate::authz::require_platform_admin(&auth)?;
    }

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

/// 绑定或解绑工作流命名运行端点（Deploy as API）。
///
/// 绑定后外部系统可经 `POST /api/v1/run/{endpoint_name}` 触发已发布版本；
/// 端点名全局唯一，冲突返回 409。全局蓝图须平台管理员操作。
pub async fn set_workflow_endpoint(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SetWorkflowEndpointReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let normalized = match req.endpoint_name.as_deref() {
        Some(raw) => {
            let name = raw.trim().to_string();
            let valid = name.len() >= 2
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !name.starts_with('-')
                && !name.ends_with('-');
            if !valid {
                return Err(ApiError::BadRequest(
                    "端点名需 2–64 位小写字母/数字/连字符，且不以连字符开头或结尾".to_string(),
                ));
            }
            Some(name)
        }
        None => None,
    };
    if let Some(name) = &normalized {
        // 保留字：避免与既有路由段冲突。
        const RESERVED: [&str; 4] = ["advanced", "health", "mcp", "webhook"];
        if RESERVED.contains(&name.as_str()) {
            return Err(ApiError::BadRequest(format!("端点名 `{name}` 为保留字")));
        }
    }

    let wf = state
        .storage
        .workflows()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }

    let row = state
        .storage
        .workflows()
        .set_endpoint_name(id, normalized.as_deref())
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            wf.project_id,
            "workflow.endpoint_set",
            "workflow",
            &id.to_string(),
            serde_json::json!({ "endpoint_name": normalized }),
        )
        .await;
    Ok(Json(serde_json::json!({
        "workflow": row,
        "run_url": normalized.as_ref().map(|n| format!("/api/v1/run/{n}")),
    })))
}
