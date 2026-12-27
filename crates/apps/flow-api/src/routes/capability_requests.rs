#![deny(warnings)]
//! 动态能力扩展请求与独立造工具工单控制面路由。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{CAPABILITY_FORGE_GUARD_VAR, RbacAction, validate_tool_key};
use flow_protocol::{CapabilityExtensionMode, ToolRuntimeKind, ToolTestCase};
use flow_storage::{
    NewCapabilityRequestParams,
    run_launch::{LaunchRequest, launch_run},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::{require_platform_admin, require_project_or_admin};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListCapabilityRequestsQuery {
    pub project_id: Option<Uuid>,
    pub origin_run_id: Option<Uuid>,
    pub status: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateCapabilityRequestBody {
    pub project_id: Option<Uuid>,
    pub origin_run_id: Option<Uuid>,
    pub origin_node_id: Option<String>,
    pub mode: Option<CapabilityExtensionMode>,
    pub title: String,
    pub problem_statement: String,
    pub desired_tool_key: Option<String>,
    pub suggested_runtime: Option<ToolRuntimeKind>,
    pub input_schema: Option<Value>,
    pub expected_output: Option<String>,
    #[serde(default)]
    pub sample_cases: Vec<ToolTestCase>,
    pub forge_workflow_key: Option<String>,
}

/// 列出动态能力扩展 / 造工具请求单（严格按项目或来源 Run 做租户权限校验）。
pub async fn list_capability_requests(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListCapabilityRequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let mut effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(origin_rid) = q.origin_run_id {
        let origin_run = state
            .storage
            .runs()
            .get_by_id(origin_rid)
            .await?
            .ok_or_else(|| ApiError::NotFound("来源 Run 不存在".to_string()))?;
        if let Some(pid) = origin_run.project_id {
            require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
            effective_pid = Some(pid);
        } else {
            require_platform_admin(&auth)?;
        }
    } else if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }

    let rows = if let Some(origin_rid) = q.origin_run_id {
        let mut items = state
            .storage
            .capability_requests()
            .list_for_origin_run(origin_rid)
            .await?;
        if let Some(st) = q.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            items.retain(|r| r.status == st);
        }
        items
    } else {
        state
            .storage
            .capability_requests()
            .list_for_project(effective_pid, q.status.as_deref())
            .await?
    };
    Ok(Json(json!({ "items": rows })))
}

/// 获取单个动态能力扩展请求单详情。
pub async fn get_capability_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row = state
        .storage
        .capability_requests()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("能力扩展请求单不存在".to_string()))?;
    require_project_or_admin(&state, &auth, row.project_id, RbacAction::ReadProject).await?;
    Ok(Json(json!(row)))
}

/// 手动或通过 MCP 发起一次动态能力扩展请求并自动触发独立造工具工作流（默认 `builtin-tool-forge`）。
pub async fn create_capability_request(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateCapabilityRequestBody>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = req.project_id.or(auth.token_project_id);
    require_project_or_admin(
        &state,
        &auth,
        effective_pid,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    crate::auth_policy::enforce_user_write_rate_limit("capability_create", auth.user_id)?;

    if req.title.trim().is_empty() || req.problem_statement.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "title 与 problem_statement 均不能为空".to_string(),
        ));
    }
    if let Some(ref desired_key) = req.desired_tool_key {
        validate_tool_key(desired_key).map_err(ApiError::BadRequest)?;
    }
    if let Some(origin_run_id) = req.origin_run_id {
        if let Some(pid) = effective_pid {
            crate::routes::ownership::ensure_run_in_project(&state, pid, origin_run_id).await?;
        } else {
            let exists = state.storage.runs().get_by_id(origin_run_id).await?;
            if exists.is_none() {
                return Err(ApiError::NotFound("关联 origin_run_id 不存在".to_string()));
            }
        }
    }

    let governance = match effective_pid {
        Some(pid) => state.storage.toolhub().get_policy(pid).await?,
        None => Default::default(),
    };
    if req.suggested_runtime == Some(ToolRuntimeKind::Wasm) && !governance.allow_wasm {
        return Err(ApiError::BadRequest(
            "当前项目策略未启用 WASM 工具运行时".to_string(),
        ));
    }
    if req.suggested_runtime == Some(ToolRuntimeKind::HttpTemplate)
        && !governance.allow_network_tools
    {
        return Err(ApiError::BadRequest(
            "当前项目策略未允许外部网络类 HTTP 模板工具".to_string(),
        ));
    }

    let forge_wf_key = req
        .forge_workflow_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&governance.default_forge_workflow_key);

    let forge_wf = state
        .storage
        .workflows()
        .get_by_key(effective_pid, forge_wf_key)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "找不到独立造工具工作流 `{forge_wf_key}`，请先执行 `zhuye-flow seed-blueprints`"
            ))
        })?;

    let mode = req.mode.unwrap_or(CapabilityExtensionMode::Async);
    let payload_json = json!({
        "title": req.title,
        "problem_statement": req.problem_statement,
        "desired_tool_key": req.desired_tool_key,
        "suggested_runtime": req.suggested_runtime,
        "input_schema": req.input_schema,
        "expected_output": req.expected_output,
        "sample_cases": req.sample_cases,
        "mode": mode,
    });

    let cap_row = state
        .storage
        .capability_requests()
        .create(NewCapabilityRequestParams {
            project_id: effective_pid,
            origin_run_id: req.origin_run_id,
            origin_node_id: req.origin_node_id.as_deref(),
            origin_attempt: None,
            mode: mode.as_str(),
            title: req.title.trim(),
            desired_tool_key: req.desired_tool_key.as_deref(),
            request_payload: payload_json,
            created_by: Some(auth.user_id),
        })
        .await?;

    let desired_key = req
        .desired_tool_key
        .clone()
        .unwrap_or_else(|| format!("custom-tool-{}", &cap_row.id.simple().to_string()[..8]));
    let forge_inputs = json!({
        "request_id": cap_row.id,
        "origin_run_id": req.origin_run_id,
        "origin_node_id": req.origin_node_id,
        "title": req.title.trim(),
        "problem_statement": req.problem_statement.trim(),
        "desired_tool_key": desired_key,
        "suggested_runtime": req.suggested_runtime.map_or("script", |r| r.as_str()),
        "input_schema": req.input_schema.unwrap_or_else(|| json!({ "type": "object" })),
        "expected_output": req.expected_output.unwrap_or_default(),
        "sample_cases": req.sample_cases,
        "auto_publish_on_green": governance.auto_publish_on_green,
        "skip_plan_approval": !governance.require_plan_approval,
        CAPABILITY_FORGE_GUARD_VAR: true,
    });

    let forge_run = launch_run(
        &state.storage,
        LaunchRequest {
            workflow: forge_wf,
            inputs: forge_inputs.clone(),
            variables: forge_inputs,
            parent_run_id: req.origin_run_id,
            triggered_by: Some(auth.user_id),
            preflight_user: Some(auth.user_id),
            available_harnesses: None,
            repository_id: None,
            base_branch: None,
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;

    let updated_req = state
        .storage
        .capability_requests()
        .attach_forge_run(cap_row.id, forge_run.id)
        .await?;
    let _ = state.storage.event_bus().notify_run_queued().await;
    if let Some(pid) = effective_pid {
        crate::routes::project_events::emit_project_event(
            &state,
            pid,
            "capability.created",
            Some(updated_req.id.to_string()),
            json!({ "forge_run_id": forge_run.id, "desired_tool_key": desired_key }),
        )
        .await;
    }

    Ok(Json(json!({
        "request": updated_req,
        "forge_run": forge_run,
    })))
}
