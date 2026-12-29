#![deny(warnings)]
//! 管理 Agent 共享辅助逻辑：资产收集、人工介入挂起、重试重置、下游触发与落库记录。

use std::collections::BTreeMap;

use flow_domain::{MANAGER_NODE_ID, redact_json_value};
use flow_protocol::{
    AgentRoleSpec, FlowEventCategory, InputFieldSpec, InteractionKind, InteractionPhase,
    ManagerDecision, ManagerTrigger, McpServerSpec, NodeRunStatus, RuleSpec, RunStatus, SkillSpec,
    TokenUsage, WorkflowSnapshot,
};
use flow_storage::{CompleteDecisionParams, NewInterventionParams, RunRow};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::manager_agent::FailedNodeContext;
use crate::state::{RunRuntimeState, emit_flow_event, persist_node_run_full};
use crate::{EngineError, WorkflowEngine};

/// 收集角色引用的技能、MCP 与工程规则冻结快照。
pub fn collect_role_assets(
    snapshot: &WorkflowSnapshot,
    role: Option<&AgentRoleSpec>,
) -> (Vec<SkillSpec>, Vec<McpServerSpec>, Vec<RuleSpec>) {
    let mut skills = Vec::new();
    let mut mcps = Vec::new();
    let mut rules = Vec::new();
    if let Some(r) = role {
        for sk in &r.skills {
            if let Some(s) = snapshot.skills.get(sk) {
                skills.push(s.clone());
            }
        }
        for mk in &r.mcp_servers {
            if let Some(m) = snapshot.mcp_servers.get(mk) {
                mcps.push(m.clone());
            }
        }
        for rk in &r.rules {
            if let Some(rl) = snapshot.rules.get(rk) {
                rules.push(rl.clone());
            } else {
                rules.push(RuleSpec {
                    key: rk.clone(),
                    name: rk.clone(),
                    content: rk.clone(),
                    ..Default::default()
                });
            }
        }
    }
    (skills, mcps, rules)
}

/// 创建并立即标记为错误/终态的介入记录。
#[allow(clippy::too_many_arguments)]
pub async fn create_failed_row(
    engine: &WorkflowEngine,
    run: &RunRow,
    seq: i32,
    trigger: ManagerTrigger,
    failed_node: Option<&FailedNodeContext>,
    harness: &str,
    model: Option<&str>,
    cache_uri: Option<&str>,
    cache_count: i32,
    fallback: &str,
    error: &str,
) -> Uuid {
    let id = engine
        .storage()
        .manager_interventions()
        .create(NewInterventionParams {
            run_id: run.id,
            project_id: run.project_id,
            seq,
            trigger_kind: trigger.as_str(),
            trigger_node_id: failed_node.map(|f| f.node_id.as_str()),
            trigger_node_attempt: failed_node.map(|f| f.attempt),
            status: "error",
            harness,
            model,
            report_cache_uri: cache_uri,
            cached_report_count: cache_count,
        })
        .await
        .map_or_else(|_| Uuid::new_v4(), |r| r.id);
    let _ = engine
        .storage()
        .manager_interventions()
        .mark_terminal(id, "error", Some(fallback), error, &json!({}))
        .await;
    id
}

/// 原地重置指定节点以供管理 Agent 指令重试，并注入 `guidance`。
pub async fn apply_retry_node(
    engine: &WorkflowEngine,
    run_id: Uuid,
    target_id: &str,
    decision: &ManagerDecision,
    state: &mut RunRuntimeState,
) -> Result<(), EngineError> {
    if let Some(guide) = decision
        .guidance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        state
            .variables
            .insert("manager_guidance".to_string(), json!(guide));
        let slot = state
            .variables
            .entry("_guidance".to_string())
            .or_insert_with(|| json!({}));
        if let Value::Object(map) = slot {
            map.insert(target_id.to_string(), json!(guide));
        }
    }
    let ids = vec![target_id.to_string()];
    engine
        .storage()
        .runs()
        .mark_nodes_reworked(run_id, &ids)
        .await?;
    engine
        .storage()
        .artifacts()
        .mark_stale_for_nodes(run_id, &ids)
        .await?;
    if let Some(t) = state.nodes.get_mut(target_id) {
        t.status = NodeRunStatus::Pending;
        t.attempt_reserved = false;
        t.before_satisfied = false;
        t.interaction_phase = None;
        t.error = None;
        t.outputs.clear();
        t.gate_result = None;
        t.route_decision = None;
    }
    Ok(())
}

/// 由管理 Agent 在失败节点或 `__manager__` 终态节点发起人工审批/结构化输入请求。
#[allow(clippy::too_many_arguments)]
pub async fn create_manager_human_request(
    engine: &WorkflowEngine,
    run: &RunRow,
    node_id: &str,
    phase: InteractionPhase,
    attempt: i32,
    prompt: &str,
    input_schema: &[InputFieldSpec],
    reject_to: Option<&str>,
    state: &mut RunRuntimeState,
) -> Result<RunStatus, EngineError> {
    let is_input = !input_schema.is_empty();
    let kind = if is_input {
        InteractionKind::Input
    } else {
        InteractionKind::Approval
    };
    let node_status = if is_input {
        NodeRunStatus::WaitingInput
    } else {
        NodeRunStatus::WaitingApproval
    };
    let run_status = if is_input {
        RunStatus::WaitingInput
    } else {
        RunStatus::WaitingApproval
    };

    if node_id != MANAGER_NODE_ID {
        let tracker = state.nodes.entry(node_id.to_string()).or_default();
        tracker.status = node_status;
        tracker.interaction_phase = Some(phase.as_str().to_string());
        persist_node_run_full(
            engine.storage(),
            run.id,
            node_id,
            attempt.max(1),
            tracker.rework_count,
            node_status,
            false,
            Some(phase.as_str()),
            tracker.git_head_sha.as_deref(),
            &tracker.outputs,
            tracker.gate_result.as_ref(),
            None,
            &tracker.usage,
            None,
            None,
            None,
        )
        .await?;
    }

    let row = engine
        .storage()
        .approvals()
        .create_interaction(
            run.id,
            run.project_id,
            node_id,
            kind,
            phase,
            prompt,
            json!({ "roles": [], "users": [] }),
            json!(input_schema),
            reject_to,
            attempt.max(1),
        )
        .await?;
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(node_id),
        FlowEventCategory::Control,
        "approval.requested",
        json!({
            "approval_id": row.id,
            "interaction_id": row.id,
            "kind": kind.as_str(),
            "phase": phase.as_str(),
            "prompt": prompt,
            "source": "manager",
        }),
    )
    .await;
    Ok(run_status)
}

/// 复用统一启动入口触发下游工作流 Run（挂接 `parent_run_id`）。
pub async fn trigger_downstream_workflow(
    engine: &WorkflowEngine,
    parent_run: &RunRow,
    workflow_key: &str,
    inputs: &BTreeMap<String, Value>,
) -> Result<Uuid, String> {
    let wf = engine
        .storage()
        .workflows()
        .get_by_key(parent_run.project_id, workflow_key)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("找不到下游工作流 `{workflow_key}`"))?;
    let next_run = flow_storage::run_launch::launch_run(
        engine.storage(),
        flow_storage::run_launch::LaunchRequest {
            workflow: wf,
            inputs: json!(inputs),
            variables: json!({}),
            parent_run_id: Some(parent_run.id),
            triggered_by: parent_run.triggered_by,
            preflight_user: None,
            available_harnesses: None,
            repository_id: parent_run.repository_id,
            base_branch: parent_run.base_branch.clone(),
            work_branch: None,
            issue_id: parent_run.issue_id,
            sandbox_overrides: None,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(next_run.id)
}

/// 查询目标节点最近一次记录的 `git_head_sha`（供回跳时 `RollbackGit` 使用）。
pub async fn find_git_head_sha(
    engine: &WorkflowEngine,
    run_id: Uuid,
    state: &RunRuntimeState,
    target_id: &str,
) -> Option<String> {
    if let Some(sha) = state
        .nodes
        .get(target_id)
        .and_then(|t| t.git_head_sha.clone())
    {
        return Some(sha);
    }
    engine
        .storage()
        .runs()
        .list_node_runs(run_id)
        .await
        .ok()?
        .into_iter()
        .rev()
        .find(|r| r.node_id == target_id && !r.is_finally && r.git_head_sha.is_some())
        .and_then(|r| r.git_head_sha)
}

/// 脱敏并合并管理 Agent 下发的变量补丁。
pub fn apply_vars_patch(vars: &mut BTreeMap<String, Value>, patch: &BTreeMap<String, Value>) {
    for (k, v) in patch {
        vars.insert(k.clone(), redact_json_value(v));
    }
}

/// 标记终态复盘已完成，防止暂停恢复后重复激活。
pub fn mark_completion_done(state: &mut RunRuntimeState) {
    state.manager_completion_done = true;
    state
        .variables
        .insert("_manager_completion_approved".to_string(), json!(true));
}

/// 持久化管理 Agent 已完成决策记录。
pub async fn record_decision_completed(
    engine: &WorkflowEngine,
    intervention_id: Uuid,
    decision: &ManagerDecision,
    triggered_run_id: Option<Uuid>,
    usage: &TokenUsage,
) {
    let dec_json = json!(decision);
    let next_steps = json!(decision.next_steps);
    let usage_json = json!(usage);
    let _ = engine
        .storage()
        .manager_interventions()
        .complete_decision(CompleteDecisionParams {
            id: intervention_id,
            decision_action: decision.action.as_str(),
            decision_json: &dec_json,
            summary: decision.summary.as_deref(),
            next_steps: &next_steps,
            triggered_run_id,
            usage: &usage_json,
        })
        .await;
}

/// 执行管理 Agent 发起的回跳（`trigger_jump_back` + 可选 `RollbackGit` 及汇报缓存镜像同步）。
#[allow(clippy::too_many_arguments)]
pub async fn execute_manager_jump_back(
    engine: &WorkflowEngine,
    run_id: Uuid,
    workflow: &flow_protocol::WorkflowIr,
    edges: &[flow_protocol::EdgeSpec],
    state: &mut RunRuntimeState,
    from_node_id: &str,
    target_id: &str,
    decision: &ManagerDecision,
    workspace_dir: &std::path::Path,
    sandbox: &flow_nodes::ActiveSandbox,
    decrypted_env: &BTreeMap<String, String>,
    cancel: &tokio_util::sync::CancellationToken,
    report_cache: &mut crate::report_cache::RunReportCache,
) -> Result<(), EngineError> {
    let _ = crate::rework::trigger_jump_back(
        engine.storage(),
        run_id,
        workflow,
        edges,
        state,
        from_node_id,
        target_id,
        &decision.reason,
        json!([]),
        crate::rework::JumpRequestOptions {
            source: Some(crate::rework::JumpTriggerSource::Manager),
            feedback: decision
                .guidance
                .clone()
                .or_else(|| Some(decision.reason.clone())),
            variables_patch: decision.variables_patch.clone(),
            workspace_policy: decision.workspace_policy,
            ..Default::default()
        },
    )
    .await?;
    if decision.workspace_policy != flow_protocol::WorkspaceJumpPolicy::RollbackGit {
        return Ok(());
    }
    if let Some(sha) = find_git_head_sha(engine, run_id, state, target_id).await {
        state.variables.insert(
            "_pending_git_rollback".to_string(),
            json!({ "target_node_id": target_id, "git_head_sha": sha }),
        );
    }
    crate::rework::apply_pending_git_rollback_if_needed(
        engine.storage(),
        run_id,
        state,
        workspace_dir,
        sandbox,
        decrypted_env,
        cancel,
    )
    .await?;
    report_cache.resync_workspace_mirror().await;
    Ok(())
}

/// 持久化管理 Agent 决策并广播 `manager.decided` 控制事件。
#[allow(clippy::too_many_arguments)]
pub async fn finalize_and_emit_manager_decision(
    engine: &WorkflowEngine,
    run_id: Uuid,
    intervention_id: Uuid,
    trigger_kind: &str,
    decision: &ManagerDecision,
    target_node_id: Option<&str>,
    triggered_run_id: Option<Uuid>,
    usage: &TokenUsage,
) {
    record_decision_completed(engine, intervention_id, decision, triggered_run_id, usage).await;
    let mut payload = json!({
        "intervention_id": intervention_id,
        "trigger_kind": trigger_kind,
        "action": decision.action.as_str(),
        "reason": decision.reason,
    });
    if let Some(tid) = target_node_id {
        payload["target_node_id"] = json!(tid);
    }
    if trigger_kind == "workflow_completed" {
        payload["triggered_run_id"] = json!(triggered_run_id);
    }
    emit_flow_event(
        engine.storage(),
        run_id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.decided",
        payload,
    )
    .await;
}

/// 若兜底策略为 `human`，创建管理 Agent 人工介入请求并返回应挂起的 `RunStatus`；否则返回 `None`。
#[allow(clippy::too_many_arguments)]
pub async fn maybe_create_fallback_human_request(
    engine: &WorkflowEngine,
    run: &RunRow,
    node_id: &str,
    phase: InteractionPhase,
    attempt: i32,
    fallback: &str,
    reason: &str,
    state: &mut RunRuntimeState,
) -> Result<Option<RunStatus>, EngineError> {
    if fallback != "human" {
        return Ok(None);
    }
    let status = create_manager_human_request(
        engine,
        run,
        node_id,
        phase,
        attempt,
        reason,
        &[],
        None,
        state,
    )
    .await?;
    Ok(Some(status))
}

/// 将管理 Agent 调用错误终态落库并广播 `manager.error`。
pub(crate) async fn finish_error_fallback(
    engine: &WorkflowEngine,
    run_id: Uuid,
    intervention_id: Uuid,
    fallback: &str,
    msg: String,
    usage: &TokenUsage,
) -> crate::manager_agent::ManagerCallOutcome {
    let usage_json = json!(usage);
    let _ = engine
        .storage()
        .manager_interventions()
        .mark_terminal(intervention_id, "error", Some(fallback), &msg, &usage_json)
        .await;
    emit_flow_event(
        engine.storage(),
        run_id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.error",
        json!({ "intervention_id": intervention_id, "error": msg }),
    )
    .await;
    crate::manager_agent::ManagerCallOutcome::ErrorFallback {
        intervention_id,
        fallback: fallback.to_string(),
        reason: msg,
    }
}
