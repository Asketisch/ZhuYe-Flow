#![deny(warnings)]
//! 动态能力扩展与独立造工具工作流编排器（L4）。
//!
//! 职责：
//! 1. 处理 Agent 节点或管理 Agent 上报的 [`CapabilityRequestPayload`]（防递归/预算/复用守卫 + 双模式衔接）；
//! 2. 执行 `toolhub_publish` 与 `toolhub_bind` 持久化节点，将验证通过的工具原子入库并记录版本与 WASM Blob；
//! 3. 在造工具工作流终态时触发 [`reconcile_completed_forge_run`]：成功则热注入原 Run 并唤醒续跑，
//!    失败或被拒则平滑转人工审批避免原 Run 永久挂起。

use std::collections::{BTreeMap, BTreeSet};

use flow_domain::{
    CAPABILITY_FORGE_GUARD_VAR, CapabilityGuardInput, CapabilityGuardOutcome,
    evaluate_capability_request_guard,
};
use flow_protocol::{
    CapabilityExtensionMode, CapabilityExtensionPolicy, CapabilityRequestPayload,
    FlowEventCategory, GateDecision, GateResult, NodeKind, NodeRunStatus, NodeSpec, RunStatus,
    TokenUsage, ToolHubSpec, WorkflowSnapshot,
};
use flow_storage::{
    NewCapabilityRequestParams, RunRow, ToolHubListFilter,
    run_launch::{LaunchRequest, launch_run},
};
use serde_json::{Value, json};

use crate::node_exec::SingleNodeOutcome;
use crate::state::emit_flow_event;
use crate::{EngineError, EngineOutcome, WorkflowEngine};

/// 解析节点生效的动态能力扩展策略（节点级覆盖工作流级，若角色显式允许则启用默认策略）。
fn resolve_effective_policy(
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
) -> CapabilityExtensionPolicy {
    if let NodeKind::Agent {
        capability_policy: Some(p),
        ..
    } = &node.kind
    {
        return p.clone();
    }
    if let Some(p) = &snapshot.workflow.capability_policy {
        return p.clone();
    }
    if let NodeKind::Agent {
        role_ref: Some(rk), ..
    } = &node.kind
        && snapshot
            .roles
            .get(rk)
            .is_some_and(|r| r.allow_dynamic_tool_request)
    {
        return CapabilityExtensionPolicy {
            enabled: true,
            ..Default::default()
        };
    }
    CapabilityExtensionPolicy::default()
}

/// 处理运行期节点或管理 Agent 提交的动态能力扩展请求。
#[allow(clippy::too_many_arguments)]
pub async fn handle_capability_request(
    engine: &WorkflowEngine,
    origin_run: &RunRow,
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
    attempt: i32,
    request: CapabilityRequestPayload,
    mut base_outputs: BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    usage: TokenUsage,
    artifacts_json: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
    global_vars: &BTreeMap<String, Value>,
) -> Result<SingleNodeOutcome, EngineError> {
    let policy = resolve_effective_policy(snapshot, node);
    let governance = match origin_run.project_id {
        Some(pid) => engine
            .storage()
            .toolhub()
            .get_policy(pid)
            .await
            .unwrap_or_default(),
        None => Default::default(),
    };
    let is_forge_run = global_vars
        .get(CAPABILITY_FORGE_GUARD_VAR)
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let existing_cnt = engine
        .storage()
        .capability_requests()
        .count_for_origin_run(origin_run.id)
        .await?;
    let published_rows = engine
        .storage()
        .toolhub()
        .list_tools(ToolHubListFilter {
            project_id: origin_run.project_id,
            published_only: true,
            ..Default::default()
        })
        .await?;
    let published_keys: BTreeSet<String> = published_rows.iter().map(|r| r.key.clone()).collect();

    let guard = evaluate_capability_request_guard(&CapabilityGuardInput {
        policy: &policy,
        governance: &governance,
        request: &request,
        is_forge_run,
        existing_requests_in_run: existing_cnt,
        published_tool_keys: &published_keys,
    });

    let mode = request.mode.unwrap_or(policy.default_mode);
    match guard {
        CapabilityGuardOutcome::Reject(reason) => {
            emit_flow_event(
                engine.storage(),
                origin_run.id,
                Some(&node.id),
                FlowEventCategory::Control,
                "capability.request_rejected",
                json!({ "reason": reason, "title": request.title }),
            )
            .await;
            return Ok(SingleNodeOutcome {
                status: NodeRunStatus::Failed,
                outputs: base_outputs,
                promoted,
                gate_result: Some(GateResult {
                    decision: GateDecision::Fail,
                    reason: format!("动态能力扩展请求被拦截: {reason}"),
                    ..Default::default()
                }),
                usage,
                error: Some(reason),
                artifacts_json,
                git_head_sha,
            });
        }
        CapabilityGuardOutcome::ReuseExisting { tool_key } => {
            let tool_row = engine
                .storage()
                .toolhub()
                .get_by_key(origin_run.project_id, &tool_key)
                .await?
                .ok_or_else(|| {
                    EngineError::Domain(format!("复用 ToolHub 工具 `{tool_key}` 未找到"))
                })?;
            let spec: ToolHubSpec = serde_json::from_value(tool_row.spec_json)
                .map_err(|e| EngineError::Domain(format!("工具规格解析失败: {e}")))?;
            let cap_row = engine
                .storage()
                .capability_requests()
                .create(NewCapabilityRequestParams {
                    project_id: origin_run.project_id,
                    origin_run_id: Some(origin_run.id),
                    origin_node_id: Some(&node.id),
                    origin_attempt: Some(attempt),
                    mode: mode.as_str(),
                    title: &request.title,
                    desired_tool_key: Some(&tool_key),
                    request_payload: serde_json::to_value(&request).unwrap_or_else(|_| json!({})),
                    created_by: origin_run.triggered_by,
                })
                .await?;
            let _ = engine
                .storage()
                .capability_requests()
                .mark_resolved(
                    cap_row.id,
                    "reused",
                    Some(&spec.key),
                    Some(&spec.version),
                    Some("ToolHub 已存在匹配的已发布工具，已直接热挂载复用"),
                )
                .await;
            emit_flow_event(
                engine.storage(),
                origin_run.id,
                Some(&node.id),
                FlowEventCategory::Control,
                "capability.tool_reused",
                json!({
                    "request_id": cap_row.id,
                    "tool_key": spec.key,
                    "tool_version": spec.version,
                }),
            )
            .await;
            let guidance = format!(
                "ToolHub 已有稳定工具 `toolhub__{}`（v{}），已直接热挂载到当前节点，请立即调用该工具继续完成任务。",
                spec.key.replace('-', "_"),
                spec.version
            );
            let mut outputs = base_outputs;
            outputs.insert("capability_request_id".to_string(), json!(cap_row.id));
            outputs.insert("reused_tool_key".to_string(), json!(spec.key));
            outputs.insert("_hot_reuse_tool_spec".to_string(), json!(spec));
            outputs.insert("_hot_reuse_guidance".to_string(), json!(guidance));
            return Ok(SingleNodeOutcome {
                status: NodeRunStatus::WaitingCapability,
                outputs,
                promoted,
                gate_result: Some(GateResult {
                    decision: GateDecision::Human,
                    reason: format!("已命中并热挂载 ToolHub 已有工具 `{tool_key}`"),
                    ..Default::default()
                }),
                usage,
                error: None,
                artifacts_json,
                git_head_sha,
            });
        }
        CapabilityGuardOutcome::AllowForge => {}
    }

    let forge_wf_key = if !policy.forge_workflow_key.trim().is_empty() {
        policy.forge_workflow_key.clone()
    } else {
        governance.default_forge_workflow_key.clone()
    };
    let forge_wf = engine
        .storage()
        .workflows()
        .get_by_key(origin_run.project_id, &forge_wf_key)
        .await?
        .ok_or_else(|| {
            EngineError::Domain(format!(
                "未找到独立造工具工作流 `{forge_wf_key}`，请先执行 `zhuye-flow seed-blueprints` 导入内置蓝图"
            ))
        })?;

    let cap_row = engine
        .storage()
        .capability_requests()
        .create(NewCapabilityRequestParams {
            project_id: origin_run.project_id,
            origin_run_id: Some(origin_run.id),
            origin_node_id: Some(&node.id),
            origin_attempt: Some(attempt),
            mode: mode.as_str(),
            title: &request.title,
            desired_tool_key: request.desired_tool_key.as_deref(),
            request_payload: serde_json::to_value(&request).unwrap_or_else(|_| json!({})),
            created_by: origin_run.triggered_by,
        })
        .await?;

    let prev_cases = crate::toolhub_metrics_hook::persist_council_and_collect_prev_cases(
        engine.storage(),
        cap_row.id,
        &request,
        snapshot,
    )
    .await;

    let auto_publish = policy
        .auto_publish_on_green
        .unwrap_or(governance.auto_publish_on_green);
    let skip_plan_approval = !governance.require_plan_approval
        || policy.skip_plan_approval_for_low_risk.unwrap_or(false);

    let desired_key = request
        .target_tool_key
        .clone()
        .or_else(|| request.desired_tool_key.clone())
        .unwrap_or_else(|| format!("custom-tool-{}", &cap_row.id.simple().to_string()[..8]));
    let forge_inputs = json!({
        "request_id": cap_row.id,
        "origin_run_id": origin_run.id,
        "origin_node_id": node.id,
        "title": request.title,
        "problem_statement": request.problem_statement,
        "desired_tool_key": desired_key,
        "action": request.action.as_str(),
        "target_tool_key": request.target_tool_key.unwrap_or_default(),
        "target_tool_version": request.target_tool_version.unwrap_or_default(),
        "failure_evidence": request.failure_evidence.unwrap_or_default(),
        "_previous_test_cases": prev_cases,
        "suggested_runtime": request.suggested_runtime.map_or("script", |r| r.as_str()),
        "input_schema": request.input_schema.unwrap_or_else(|| json!({ "type": "object" })),
        "expected_output": request.expected_output.unwrap_or_default(),
        "sample_cases": request.sample_cases,
        "auto_publish_on_green": auto_publish,
        "skip_plan_approval": skip_plan_approval,
        CAPABILITY_FORGE_GUARD_VAR: true,
    });
    let forge_run = launch_run(
        engine.storage(),
        LaunchRequest {
            workflow: forge_wf,
            inputs: forge_inputs.clone(),
            variables: forge_inputs,
            parent_run_id: Some(origin_run.id),
            triggered_by: origin_run.triggered_by,
            preflight_user: None,
            available_harnesses: None,
            repository_id: None,
            base_branch: None,
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;

    engine
        .storage()
        .capability_requests()
        .attach_forge_run(cap_row.id, forge_run.id)
        .await?;

    emit_flow_event(
        engine.storage(),
        origin_run.id,
        Some(&node.id),
        FlowEventCategory::Control,
        "capability.forge_triggered",
        json!({
            "request_id": cap_row.id,
            "forge_run_id": forge_run.id,
            "forge_workflow_key": forge_wf_key,
            "mode": mode.as_str(),
            "title": request.title,
        }),
    )
    .await;

    base_outputs.insert("capability_request_id".to_string(), json!(cap_row.id));
    base_outputs.insert("forge_run_id".to_string(), json!(forge_run.id));
    base_outputs.insert("capability_mode".to_string(), json!(mode.as_str()));

    if mode == CapabilityExtensionMode::WaitAndResume {
        Ok(SingleNodeOutcome {
            status: NodeRunStatus::WaitingCapability,
            outputs: base_outputs,
            promoted,
            gate_result: Some(GateResult {
                decision: GateDecision::Human,
                reason: format!(
                    "已触发独立造工具工作流（Run {}），当前 Run 挂起等待工具审核测试发布后自动热加载续跑",
                    forge_run.id
                ),
                ..Default::default()
            }),
            usage,
            error: None,
            artifacts_json,
            git_head_sha,
        })
    } else {
        Ok(SingleNodeOutcome {
            status: NodeRunStatus::Succeeded,
            outputs: base_outputs,
            promoted,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: format!(
                    "已异步触发独立造工具工作流（Run {}），新工具发布后可供后续 Run 复用",
                    forge_run.id
                ),
                ..Default::default()
            }),
            usage,
            error: None,
            artifacts_json,
            git_head_sha,
        })
    }
}

/// 独立造工具工作流进入终态后的联动回调：热加载新工具并自动唤醒等待中的原工作流 Run。
pub async fn reconcile_completed_forge_run(
    engine: &WorkflowEngine,
    forge_run: &RunRow,
    outcome: &EngineOutcome,
) {
    if !outcome.status.is_terminal() {
        return;
    }
    let Ok(Some(cap_req)) = engine
        .storage()
        .capability_requests()
        .get_by_forge_run(forge_run.id)
        .await
    else {
        return;
    };
    let (Some(origin_run_id), Some(origin_node_id)) =
        (cap_req.origin_run_id, cap_req.origin_node_id.as_deref())
    else {
        return;
    };
    if cap_req.mode != CapabilityExtensionMode::WaitAndResume.as_str() {
        return;
    }

    if outcome.status == RunStatus::Succeeded
        && let Some(tool_key) = cap_req.resolved_tool_key.as_deref()
        && let Ok(Some(tool_row)) = engine
            .storage()
            .toolhub()
            .get_by_key(cap_req.project_id, tool_key)
            .await
        && let Ok(spec) = serde_json::from_value::<ToolHubSpec>(tool_row.spec_json)
    {
        let guidance = format!(
            "独立造工具工作流（Run {}）已通过审核与沙箱测试并发布工具 `toolhub__{}`（v{}）。新工具已自动热挂载到本节点，请立即调用该工具继续完成任务。",
            forge_run.id,
            spec.key.replace('-', "_"),
            spec.version
        );
        if let Ok(true) = engine
            .storage()
            .capability_requests()
            .resume_waiting_capability_run(origin_run_id, origin_node_id, &spec, &guidance)
            .await
        {
            emit_flow_event(
                engine.storage(),
                origin_run_id,
                Some(origin_node_id),
                FlowEventCategory::Control,
                "capability.resumed_with_tool",
                json!({
                    "request_id": cap_req.id,
                    "forge_run_id": forge_run.id,
                    "tool_key": spec.key,
                    "tool_version": spec.version,
                }),
            )
            .await;
            let _ = engine.storage().event_bus().notify_run_queued().await;
            return;
        }
    }

    let final_req_status = match outcome.status {
        RunStatus::Cancelled => "cancelled",
        RunStatus::Succeeded => "rejected",
        _ => "failed",
    };
    let note = outcome
        .error
        .as_deref()
        .unwrap_or("独立造工具工作流未产出可用工具");
    if cap_req.status == "forging" {
        let _ = engine
            .storage()
            .capability_requests()
            .mark_resolved(cap_req.id, final_req_status, None, None, Some(note))
            .await;
    }
    let prompt = format!(
        "关联的独立造工具工作流（Run {}）结束状态为 `{}`（{}），未能热挂载预期工具。请决定：补充引导继续重跑原节点、放行跳过或终止 Run。",
        forge_run.id,
        outcome.status.as_str(),
        note
    );
    if let Ok(true) = engine
        .storage()
        .capability_requests()
        .fallback_waiting_capability_to_approval(
            origin_run_id,
            cap_req.project_id,
            origin_node_id,
            cap_req.origin_attempt.unwrap_or(1),
            &prompt,
        )
        .await
    {
        emit_flow_event(
            engine.storage(),
            origin_run_id,
            Some(origin_node_id),
            FlowEventCategory::Control,
            "capability.fallback_to_approval",
            json!({
                "request_id": cap_req.id,
                "forge_run_id": forge_run.id,
                "reason": note,
            }),
        )
        .await;
    }
}
