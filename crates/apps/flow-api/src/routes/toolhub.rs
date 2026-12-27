#![deny(warnings)]
//! 内置 ToolHub REST 路由：工具注册、版本发布/回滚/废弃、跨项目复用安装、静态校验与项目治理策略。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, validate_toolhub_spec};
use flow_protocol::{ToolHubGovernancePolicy, ToolHubSpec};
use flow_storage::{ToolHubListFilter, UpsertToolHubParams};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_project_or_admin;
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListToolHubQuery {
    pub project_id: Option<Uuid>,
    pub q: Option<String>,
    pub runtime_kind: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub published_only: bool,
}

#[derive(Deserialize)]
pub struct CreateToolHubReq {
    pub project_id: Option<Uuid>,
    pub spec: ToolHubSpec,
    #[serde(default)]
    pub changelog: String,
    #[serde(default)]
    pub publish_now: bool,
}

#[derive(Deserialize)]
pub struct PublishToolReq {
    pub version: Option<String>,
}

#[derive(Deserialize)]
pub struct RollbackToolReq {
    pub version: String,
}

#[derive(Deserialize)]
pub struct InstallToolReq {
    pub project_id: Uuid,
    pub key_override: Option<String>,
}

#[derive(Deserialize)]
pub struct ValidateToolReq {
    pub project_id: Option<Uuid>,
    pub spec: Option<ToolHubSpec>,
    pub toml: Option<String>,
}

/// 列出可见的 ToolHub 工具（项目级 + 全局内置；禁止无项目上下文时泄漏跨租户私有工具）。
pub async fn list_tools(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListToolHubQuery>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let rows = state
        .storage
        .toolhub()
        .list_tools(ToolHubListFilter {
            project_id: effective_pid,
            query: q.q.as_deref(),
            category: None,
            runtime_kind: q.runtime_kind.as_deref(),
            status: q.status.as_deref(),
            published_only: q.published_only,
        })
        .await?;
    Ok(Json(json!({ "items": rows })))
}

/// 创建或升级 ToolHub 工具及版本快照（先过 `flow-domain` 静态契约与项目治理策略校验）。
pub async fn create_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateToolHubReq>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = req.project_id.or(auth.token_project_id);
    require_project_or_admin(
        &state,
        &auth,
        effective_pid,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;

    let policy = match effective_pid {
        Some(pid) => Some(state.storage.toolhub().get_policy(pid).await?),
        None => None,
    };
    if let Err(errs) = validate_toolhub_spec(&req.spec, policy.as_ref()) {
        return Err(ApiError::BadRequest(format!(
            "ToolHub 工具定义未通过校验: {}",
            errs.join("; ")
        )));
    }

    let changelog = if req.changelog.trim().is_empty() {
        "通过控制面 API 注册/更新工具版本"
    } else {
        req.changelog.trim()
    };
    let saved = state
        .storage
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: effective_pid,
            spec: &req.spec,
            artifact_uri: None,
            artifact_sha256: None,
            test_report: json!({}),
            changelog,
            source_run_id: None,
            actor_id: Some(auth.user_id),
            is_builtin: false,
            publish_now: req.publish_now,
        })
        .await?;
    Ok(Json(json!(saved)))
}

/// 获取单个 ToolHub 工具详情及其历史版本列表。
pub async fn get_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".to_string()))?;
    if let Some(pid) = row.project_id
        && !row.shared
    {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let versions = state.storage.toolhub().list_versions(row.id).await?;
    Ok(Json(json!({ "tool": row, "versions": versions })))
}

/// 获取指定 ToolHub 工具的全部版本快照。
pub async fn list_tool_versions(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".to_string()))?;
    if let Some(pid) = row.project_id
        && !row.shared
    {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let versions = state.storage.toolhub().list_versions(row.id).await?;
    Ok(Json(json!({ "items": versions })))
}

/// 发布指定版本为稳定可用状态（未传 version 时发布最新版本）。
pub async fn publish_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<PublishToolReq>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".to_string()))?;
    require_project_or_admin(
        &state,
        &auth,
        row.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let target_ver = req
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let updated = state
        .storage
        .toolhub()
        .activate_version(id, target_ver)
        .await?;
    Ok(Json(json!(updated)))
}

/// 废弃指定 ToolHub 工具（保留历史版本审计，禁止新 Run 默认绑定）。
pub async fn deprecate_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".to_string()))?;
    require_project_or_admin(
        &state,
        &auth,
        row.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let updated = state.storage.toolhub().deprecate_tool(id).await?;
    Ok(Json(json!(updated)))
}

/// 将 ToolHub 工具的生效版本回滚到指定历史 SemVer 版本。
pub async fn rollback_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<RollbackToolReq>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".to_string()))?;
    require_project_or_admin(
        &state,
        &auth,
        row.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let ver = req.version.trim();
    if ver.is_empty() {
        return Err(ApiError::BadRequest("回滚目标版本号不能为空".to_string()));
    }
    let updated = state
        .storage
        .toolhub()
        .activate_version(id, Some(ver))
        .await?;
    Ok(Json(json!(updated)))
}

/// 将全局内置或其他可见项目的 ToolHub 工具一键复制安装到目标项目复用。
pub async fn install_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<InstallToolReq>,
) -> Result<Json<Value>, ApiError> {
    let src = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("源 ToolHub 工具不存在".to_string()))?;
    if let Some(src_pid) = src.project_id
        && !src.shared
    {
        require_project_permission(&state, &auth, src_pid, RbacAction::ReadProject).await?;
    }
    require_project_permission(
        &state,
        &auth,
        req.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;

    let mut spec: ToolHubSpec = serde_json::from_value(src.spec_json)
        .map_err(|e| ApiError::Internal(format!("源工具规格解析失败: {e}")))?;
    if let Some(over) = req
        .key_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        spec.key = over.to_string();
    }
    let policy = state.storage.toolhub().get_policy(req.project_id).await?;
    if let Err(errs) = validate_toolhub_spec(&spec, Some(&policy)) {
        return Err(ApiError::BadRequest(format!(
            "安装到目标项目时未通过策略校验: {}",
            errs.join("; ")
        )));
    }
    let saved = state
        .storage
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: Some(req.project_id),
            spec: &spec,
            artifact_uri: None,
            artifact_sha256: None,
            test_report: json!({ "installed_from_tool_id": src.id }),
            changelog: &format!("从 ToolHub 工具 `{}` 安装复用", src.key),
            source_run_id: None,
            actor_id: Some(auth.user_id),
            is_builtin: false,
            publish_now: true,
        })
        .await?;
    Ok(Json(json!(saved)))
}

/// 静态校验 ToolHub 工具定义（支持 JSON `spec` 或原始 `toml` 文本）。
pub async fn validate_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ValidateToolReq>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = req.project_id.or(auth.token_project_id);
    let policy = if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
        Some(state.storage.toolhub().get_policy(pid).await?)
    } else {
        None
    };

    let spec = if let Some(s) = req.spec {
        s
    } else if let Some(raw_toml) = req.toml {
        toml::from_str::<ToolHubSpec>(&raw_toml)
            .map_err(|e| ApiError::BadRequest(format!("TOML 语法解析失败: {e}")))?
    } else {
        return Err(ApiError::BadRequest(
            "必须提供 spec 或 toml 参数".to_string(),
        ));
    };

    match validate_toolhub_spec(&spec, policy.as_ref()) {
        Ok(warnings) => Ok(Json(
            json!({ "valid": true, "warnings": warnings, "errors": [], "spec": spec }),
        )),
        Err(errs) => Ok(Json(
            json!({ "valid": false, "warnings": [], "errors": errs, "spec": spec }),
        )),
    }
}

/// 读取项目级 ToolHub 治理与审批策略（未配置时返回安全默认值：双人工审批）。
pub async fn get_project_policy(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let policy = state.storage.toolhub().get_policy(project_id).await?;
    Ok(Json(json!(policy)))
}

/// 更新项目级 ToolHub 治理与审批策略。
pub async fn update_project_policy(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(policy): Json<ToolHubGovernancePolicy>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    if policy.default_forge_workflow_key.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "default_forge_workflow_key 不能为空".to_string(),
        ));
    }
    let saved = state
        .storage
        .toolhub()
        .upsert_policy(project_id, &policy)
        .await?;
    Ok(Json(json!(saved)))
}
