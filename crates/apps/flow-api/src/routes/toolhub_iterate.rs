#![deny(warnings)]
//! ToolHub 运行指标查询与触发 SemVer 自迭代工作流路由。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{CAPABILITY_FORGE_GUARD_VAR, RbacAction};
use flow_protocol::{CapabilityExtensionMode, CapabilityRequestAction, ToolHubSpec};
use flow_storage::NewCapabilityRequestParams;
use flow_storage::run_launch::{LaunchRequest, launch_run};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_project_or_admin;
use crate::error::ApiError;

#[derive(Debug, Default, Deserialize)]
pub struct IterateToolReq {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub problem_statement: String,
    #[serde(default)]
    pub failure_evidence: String,
    #[serde(default)]
    pub forge_workflow_key: Option<String>,
}

/// `GET /api/v1/toolhub/tools/{id}/metrics`：返回调用总数、成功率、平均耗时与最近失败证据。
pub async fn get_tool_metrics(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let tool = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".into()))?;
    if let Some(pid) = tool.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let summary = state
        .storage
        .toolhub_metrics()
        .get_tool_metrics(tool.id, &tool.key)
        .await?;
    Ok(Json(json!(summary)))
}

/// `POST /api/v1/toolhub/tools/{id}/iterate`：基于既有工具与失败证据发起独立自迭代研发流。
pub async fn iterate_tool(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<IterateToolReq>,
) -> Result<Json<Value>, ApiError> {
    let tool = state
        .storage
        .toolhub()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("ToolHub 工具不存在".into()))?;
    let effective_pid = tool.project_id.or(auth.token_project_id);
    require_project_or_admin(
        &state,
        &auth,
        effective_pid,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;

    let governance = match effective_pid {
        Some(pid) => state.storage.toolhub().get_policy(pid).await?,
        None => Default::default(),
    };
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

    let baseline_version = tool
        .published_version
        .clone()
        .unwrap_or_else(|| tool.latest_version.clone());
    let prev_spec: Option<ToolHubSpec> = serde_json::from_value(tool.spec_json.clone()).ok();
    let prev_cases = prev_spec
        .as_ref()
        .map_or_else(|| json!([]), |s| json!(s.test_cases));
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || format!("迭代优化工具 {} ({})", tool.key, baseline_version),
            ToString::to_string,
        );
    let evidence = if req.failure_evidence.trim().is_empty() {
        let metrics = state
            .storage
            .toolhub_metrics()
            .get_tool_metrics(tool.id, &tool.key)
            .await
            .ok();
        metrics
            .map(|m| {
                m.recent_failures
                    .iter()
                    .take(5)
                    .map(|f| {
                        format!(
                            "[v{}] {}",
                            f.tool_version,
                            f.error_summary.as_deref().unwrap_or("执行失败")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    } else {
        req.failure_evidence.trim().to_string()
    };
    let problem = if req.problem_statement.trim().is_empty() {
        format!(
            "基于线上失败证据与新需求迭代工具 `{}`（基线 {baseline_version}）",
            tool.key
        )
    } else {
        req.problem_statement.trim().to_string()
    };

    let payload_json = json!({
        "title": title,
        "problem_statement": problem,
        "action": CapabilityRequestAction::Iterate.as_str(),
        "target_tool_key": tool.key,
        "target_tool_version": baseline_version,
        "desired_tool_key": tool.key,
        "failure_evidence": evidence,
        "mode": CapabilityExtensionMode::Async,
    });
    let cap_row = state
        .storage
        .capability_requests()
        .create(NewCapabilityRequestParams {
            project_id: effective_pid,
            origin_run_id: None,
            origin_node_id: None,
            origin_attempt: None,
            mode: CapabilityExtensionMode::Async.as_str(),
            title: &title,
            desired_tool_key: Some(&tool.key),
            request_payload: payload_json,
            created_by: Some(auth.user_id),
        })
        .await?;
    let _ = state
        .storage
        .toolhub_metrics()
        .set_request_council_fields(
            cap_row.id,
            CapabilityRequestAction::Iterate.as_str(),
            Some(&tool.key),
            Some(&baseline_version),
            Some(&evidence),
            None,
        )
        .await;

    let forge_inputs = json!({
        "request_id": cap_row.id,
        "origin_run_id": "",
        "title": title,
        "problem_statement": problem,
        "desired_tool_key": tool.key,
        "action": "iterate",
        "target_tool_key": tool.key,
        "target_tool_version": baseline_version,
        "failure_evidence": evidence,
        "_previous_test_cases": prev_cases,
        "suggested_runtime": tool.runtime_kind,
        "expected_output": "保持向后兼容并递增 SemVer，全量通过既有回归用例与新增用例",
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
            parent_run_id: None,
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
    Ok(Json(json!({
        "request": updated_req,
        "forge_run": forge_run,
    })))
}
