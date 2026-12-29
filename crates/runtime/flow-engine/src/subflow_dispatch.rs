#![deny(warnings)]
//! 通用子工作流异步派发与终态唤醒协调器（L4）。
//!
//! 职责：
//! 1. 为静态 `NodeKind::SubFlow`（`SuspendAndResume`）、Agent 动态 `invoke_subworkflow`
//!    与管理 Agent `trigger_workflow(wait_and_resume = true)` 提供统一的子 Run 派发与关联登记；
//! 2. 在任意子 Run 到达终态时触发 [`reconcile_completed_subflow_run`]：
//!    - 成功或 `continue_with_error`：把子流变量与状态写入父 Run 并原子唤醒回 `queued`；
//!    - 失败/取消且 `fallback_approval`：平滑降级为人工审批防止父 Run 永久挂起；
//!    - 失败/取消且 `fail`：唤醒父 Run 由 `reconcile_waiting_interactions` 统一走 `OnFailure` / 失败收尾。

use std::collections::BTreeMap;

use flow_domain::{
    SubflowGuardInput, SubflowGuardOutcome, build_child_guard_vars,
    evaluate_subflow_invocation_guard, extract_subflow_chain, extract_subflow_depth,
    redact_json_value, strip_reserved_subflow_vars,
};
use flow_protocol::{
    DynamicSubflowPayload, FlowEventCategory, GateDecision, GateResult, NodeKind, NodeRunStatus,
    NodeSpec, RunStatus, SubFlowFailurePolicy, SubFlowSandboxPolicy, SubflowInvocationPolicy,
    TokenUsage, WorkflowSnapshot,
};
use flow_storage::{
    NewSubflowInvocationParams, RunRow, WorkflowRow,
    run_launch::{LaunchRequest, launch_run},
};
use serde_json::{Value, json};

use crate::node_exec::SingleNodeOutcome;
use crate::state::emit_flow_event;
use crate::{EngineError, EngineOutcome, WorkflowEngine};

/// 解析节点生效的动态子工作流调用策略（节点级覆写工作流级）。
pub fn resolve_effective_subflow_policy(
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
) -> SubflowInvocationPolicy {
    if let NodeKind::Agent {
        subflow_policy: Some(p),
        ..
    } = &node.kind
    {
        return p.clone();
    }
    snapshot.workflow.subflow_policy.clone().unwrap_or_default()
}

/// 统一加载目标工作流（支持按修订号锁定版本）。
pub(crate) async fn load_target_workflow_row(
    engine: &WorkflowEngine,
    project_id: Option<uuid::Uuid>,
    workflow_ref: &str,
    version_pin: Option<i32>,
) -> Result<WorkflowRow, EngineError> {
    let wf = engine
        .storage()
        .workflows()
        .get_by_key(project_id, workflow_ref)
        .await?
        .ok_or_else(|| EngineError::Domain(format!("子工作流 `{workflow_ref}` 不存在")))?;
    if let Some(pin) = version_pin {
        let rev_row = engine
            .storage()
            .workflows()
            .get_revision(wf.id, pin)
            .await?
            .ok_or_else(|| {
                EngineError::Domain(format!("子工作流 `{workflow_ref}` 修订 v{pin} 不存在"))
            })?;
        return Ok(WorkflowRow {
            published_revision: Some(pin),
            current_revision: pin,
            source_toml: rev_row.source_toml,
            resolved_ir: rev_row.resolved_ir,
            ..wf
        });
    }
    Ok(wf)
}

/// 子工作流异步挂起派发参数。
pub struct SuspendSubflowParams<'a> {
    pub parent_run: &'a RunRow,
    pub parent_workflow_key: &'a str,
    pub parent_node_id: &'a str,
    pub parent_attempt: i32,
    pub source_kind: &'a str,
    pub workflow_ref: &'a str,
    pub version_pin: Option<i32>,
    pub raw_inputs: BTreeMap<String, Value>,
    pub wait_and_resume: bool,
    pub on_failure: SubFlowFailurePolicy,
    pub sandbox_policy: SubFlowSandboxPolicy,
    pub output_mapping: BTreeMap<String, String>,
    pub parent_vars: &'a BTreeMap<String, Value>,
    pub parent_depth: u8,
}

/// 派发子 Run 并登记 `subflow_invocations` 关联记录。
pub async fn launch_and_record_subflow(
    engine: &WorkflowEngine,
    params: SuspendSubflowParams<'_>,
) -> Result<RunRow, EngineError> {
    let wf = load_target_workflow_row(
        engine,
        params.parent_run.project_id,
        params.workflow_ref,
        params.version_pin,
    )
    .await?;

    let mut clean_inputs = strip_reserved_subflow_vars(&params.raw_inputs);
    let mut initial_vars = clean_inputs.clone();
    let chain = extract_subflow_chain(params.parent_vars, params.parent_workflow_key);
    let depth = extract_subflow_depth(params.parent_vars, params.parent_depth);
    let guard_vars = build_child_guard_vars(
        &chain,
        params.parent_workflow_key,
        params.workflow_ref,
        depth,
    );
    initial_vars.extend(guard_vars);

    if params.sandbox_policy == SubFlowSandboxPolicy::ShareParent
        && let Some(sid) = params.parent_run.sandbox_id
    {
        initial_vars.insert("_parent_sandbox_id".to_string(), json!(sid));
    } else if params.sandbox_policy == SubFlowSandboxPolicy::SeedFromParent {
        initial_vars.insert(
            "_seed_from_parent_run_id".to_string(),
            json!(params.parent_run.id),
        );
    }

    // `inputs` 仅保留业务入参，守卫标记写入 `variables`。
    clean_inputs.remove("_parent_sandbox_id");
    let child_run = launch_run(
        engine.storage(),
        LaunchRequest {
            workflow: wf,
            inputs: Value::Object(clean_inputs),
            variables: Value::Object(initial_vars),
            parent_run_id: Some(params.parent_run.id),
            triggered_by: params.parent_run.triggered_by,
            preflight_user: None,
            available_harnesses: None,
            repository_id: params.parent_run.repository_id,
            base_branch: params.parent_run.base_branch.clone(),
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;

    engine
        .storage()
        .subflow_invocations()
        .create_invocation(NewSubflowInvocationParams {
            project_id: params.parent_run.project_id,
            parent_run_id: params.parent_run.id,
            parent_node_id: params.parent_node_id,
            parent_attempt: params.parent_attempt.max(1),
            source_kind: params.source_kind,
            child_workflow_key: params.workflow_ref,
            child_version_pin: params.version_pin,
            child_run_id: child_run.id,
            wait_and_resume: params.wait_and_resume,
            on_failure: params.on_failure.as_str(),
            sandbox_policy: params.sandbox_policy.as_str(),
            output_mapping: json!(params.output_mapping),
        })
        .await?;

    emit_flow_event(
        engine.storage(),
        params.parent_run.id,
        Some(params.parent_node_id),
        FlowEventCategory::Control,
        "subflow.dispatched",
        json!({
            "child_run_id": child_run.id,
            "child_workflow_key": params.workflow_ref,
            "source_kind": params.source_kind,
            "wait_and_resume": params.wait_and_resume,
            "on_failure": params.on_failure.as_str(),
        }),
    )
    .await;
    let _ = engine.storage().event_bus().notify_run_queued().await;
    Ok(child_run)
}

/// 处理 Agent 节点在执行期通过 `invoke_subworkflow` 提交的动态子工作流请求。
#[allow(clippy::too_many_arguments)]
pub async fn handle_dynamic_subflow_request(
    engine: &WorkflowEngine,
    parent_run: &RunRow,
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
    attempt: i32,
    request: DynamicSubflowPayload,
    mut base_outputs: BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    usage: TokenUsage,
    artifacts_json: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
    global_vars: &BTreeMap<String, Value>,
    depth: u8,
) -> Result<SingleNodeOutcome, EngineError> {
    let policy = resolve_effective_subflow_policy(snapshot, node);
    let existing_cnt = engine
        .storage()
        .subflow_invocations()
        .count_for_parent_run(parent_run.id)
        .await?;
    let chain = extract_subflow_chain(global_vars, &snapshot.workflow.key);
    let cur_depth = extract_subflow_depth(global_vars, depth);

    if let SubflowGuardOutcome::Reject(reason) =
        evaluate_subflow_invocation_guard(&SubflowGuardInput {
            policy: &policy,
            request: &request,
            current_workflow_key: &snapshot.workflow.key,
            ancestor_chain: &chain,
            current_depth: cur_depth,
            existing_invocations_in_run: existing_cnt,
        })
    {
        emit_flow_event(
            engine.storage(),
            parent_run.id,
            Some(&node.id),
            FlowEventCategory::Control,
            "subflow.request_rejected",
            json!({ "reason": reason, "workflow_ref": request.workflow_ref }),
        )
        .await;
        return Ok(SingleNodeOutcome {
            status: NodeRunStatus::Failed,
            outputs: base_outputs,
            promoted,
            gate_result: Some(GateResult {
                decision: GateDecision::Fail,
                reason: format!("动态子工作流调用被守卫拦截: {reason}"),
                ..Default::default()
            }),
            usage,
            error: Some(reason),
            artifacts_json,
            git_head_sha,
        });
    }

    let wait_and_resume = request
        .wait_and_resume
        .unwrap_or(policy.default_wait_and_resume);
    let on_failure = request.on_failure.unwrap_or(SubFlowFailurePolicy::Fail);
    let sandbox_policy = request
        .sandbox_policy
        .unwrap_or(SubFlowSandboxPolicy::Isolate);

    let child_run = launch_and_record_subflow(
        engine,
        SuspendSubflowParams {
            parent_run,
            parent_workflow_key: &snapshot.workflow.key,
            parent_node_id: &node.id,
            parent_attempt: attempt,
            source_kind: "dynamic_agent",
            workflow_ref: &request.workflow_ref,
            version_pin: request.version_pin,
            raw_inputs: request.inputs.clone(),
            wait_and_resume,
            on_failure,
            sandbox_policy,
            output_mapping: request.output_mapping.clone(),
            parent_vars: global_vars,
            parent_depth: cur_depth,
        },
    )
    .await?;

    base_outputs.insert("child_run_id".to_string(), json!(child_run.id));
    base_outputs.insert(
        "child_workflow_key".to_string(),
        json!(request.workflow_ref),
    );
    base_outputs.insert(
        "subflow_wait_and_resume".to_string(),
        json!(wait_and_resume),
    );

    if wait_and_resume {
        Ok(SingleNodeOutcome {
            status: NodeRunStatus::WaitingSubflow,
            outputs: base_outputs,
            promoted,
            gate_result: Some(GateResult {
                decision: GateDecision::Human,
                reason: format!(
                    "已派发子工作流 `{}`（Run {}），父 Run 挂起并释放租约，等待子流完成后自动唤醒续跑",
                    request.workflow_ref, child_run.id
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
                    "已异步派发子工作流 `{}`（Run {}），不阻塞父 Run 继续执行",
                    request.workflow_ref, child_run.id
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

/// 任意子工作流进入终态后的联动回调：按关联记录与 `on_failure` 策略唤醒父 Run 或降级人工审批。
pub async fn reconcile_completed_subflow_run(
    engine: &WorkflowEngine,
    child_run: &RunRow,
    outcome: &EngineOutcome,
) {
    if !outcome.status.is_terminal() {
        return;
    }
    let Ok(Some(inv)) = engine
        .storage()
        .subflow_invocations()
        .get_by_child_run(child_run.id)
        .await
    else {
        return;
    };
    if inv.status != "running" {
        return;
    }

    let fresh_vars = engine
        .storage()
        .runs()
        .get_by_id(child_run.id)
        .await
        .ok()
        .flatten()
        .map(|r| r.variables)
        .unwrap_or_else(|| child_run.variables.clone());
    let summary = json!({
        "child_run_id": child_run.id,
        "child_workflow_key": inv.child_workflow_key,
        "child_status": outcome.status.as_str(),
        "child_variables": redact_json_value(&fresh_vars),
        "error": outcome.error,
        "output_mapping": inv.output_mapping,
        "on_failure": inv.on_failure,
        "source_kind": inv.source_kind,
    });

    let failed = outcome.status != RunStatus::Succeeded;
    if failed
        && inv.wait_and_resume
        && inv.on_failure == SubFlowFailurePolicy::FallbackApproval.as_str()
    {
        let note = outcome.error.as_deref().unwrap_or("子工作流未能成功完成");
        let prompt = format!(
            "关联子工作流 `{}`（Run {}）结束状态为 `{}`（{}）。请选择：补充引导重跑、放行跳过或终止父 Run。",
            inv.child_workflow_key,
            child_run.id,
            outcome.status.as_str(),
            note
        );
        if let Ok(true) = engine
            .storage()
            .subflow_invocations()
            .fallback_subflow_to_approval(inv.id, &prompt, outcome.error.as_deref())
            .await
        {
            emit_flow_event(
                engine.storage(),
                inv.parent_run_id,
                Some(&inv.parent_node_id),
                FlowEventCategory::Control,
                "subflow.fallback_to_approval",
                json!({
                    "invocation_id": inv.id,
                    "child_run_id": child_run.id,
                    "child_workflow_key": inv.child_workflow_key,
                    "reason": note,
                }),
            )
            .await;
            return;
        }
    }

    let is_dynamic_agent = inv.source_kind == "dynamic_agent";
    let guidance = if is_dynamic_agent {
        Some(if failed {
            format!(
                "此前调用的子工作流 `{}`（Run {}）结束状态为 `{}`（{}），请根据结果决定后续步骤。",
                inv.child_workflow_key,
                child_run.id,
                outcome.status.as_str(),
                outcome.error.as_deref().unwrap_or("无详细错误")
            )
        } else {
            format!(
                "此前调用的子工作流 `{}`（Run {}）已成功完成，结果已写入变量 `_subflow_results.{}`，请继续完成原任务。",
                inv.child_workflow_key, child_run.id, inv.parent_node_id
            )
        })
    } else {
        None
    };

    let should_rework_node = is_dynamic_agent
        && (!failed || inv.on_failure == SubFlowFailurePolicy::ContinueWithError.as_str());
    let final_status = match outcome.status {
        RunStatus::Succeeded => "succeeded",
        RunStatus::Cancelled => "cancelled",
        _ => "failed",
    };

    if let Ok(woke) = engine
        .storage()
        .subflow_invocations()
        .resolve_and_requeue_parent(
            inv.id,
            final_status,
            &summary,
            outcome.error.as_deref(),
            guidance.as_deref(),
            should_rework_node,
        )
        .await
        && woke
    {
        emit_flow_event(
            engine.storage(),
            inv.parent_run_id,
            Some(&inv.parent_node_id),
            FlowEventCategory::Control,
            "subflow.parent_woken",
            json!({
                "invocation_id": inv.id,
                "child_run_id": child_run.id,
                "child_workflow_key": inv.child_workflow_key,
                "child_status": final_status,
            }),
        )
        .await;
        let _ = engine.storage().event_bus().notify_run_queued().await;
    }
}
