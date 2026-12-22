#![deny(warnings)]
//! 管理 Agent 决策执行器：将结构化决策安全落地到 DAG 状态机、PostgreSQL 与下游工作流触发。

use std::collections::BTreeMap;
use std::path::Path;

use flow_domain::MANAGER_NODE_ID;
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    EdgeSpec, FlowEventCategory, InteractionPhase, ManagerDecisionAction, ManagerTrigger,
    RunStatus, WorkflowSnapshot, WorkspaceJumpPolicy,
};
use flow_storage::RunRow;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::manager_agent::{
    FailedNodeContext, ManagerCallOutcome, ManagerInvokeParams, invoke_manager_agent,
};
use crate::manager_helpers::{
    apply_retry_node, apply_vars_patch, create_manager_human_request, find_git_head_sha,
    mark_completion_done, record_decision_completed, trigger_downstream_workflow,
};
use crate::report_cache::RunReportCache;
use crate::resume::finalize_resumed_pass;
use crate::rework::{
    JumpRequestOptions, JumpTriggerSource, apply_pending_git_rollback_if_needed, trigger_jump_back,
};
use crate::state::{RunRuntimeState, emit_flow_event};
use crate::{EngineError, WorkflowEngine};

/// 管理 Agent 决策处理后，调度主循环应执行的下一步控制流动作。
pub enum ManagerLoopDirective {
    /// 故障已修复或触发终态返工，继续 DAG 调度主循环。
    ContinueLoop,
    /// 转人工审批或结构化输入，挂起当前 Run。
    Suspend(RunStatus),
    /// 终止主循环并标记 Run 失败。
    Fail(String),
    /// 终态复盘完成，继续执行 `finally_nodes` 并以 `Succeeded` 结束。
    FinishSucceeded,
}

/// 在并发批次出现未捕获节点失败时激活管理 Agent 并落地恢复决策。
#[allow(clippy::too_many_arguments)]
pub async fn handle_batch_failure(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    failures: &[FailedNodeContext],
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
    report_cache: &mut RunReportCache,
) -> Result<ManagerLoopDirective, EngineError> {
    let Some(spec) = snapshot
        .workflow
        .manager
        .as_ref()
        .filter(|m| m.enabled && m.on_node_failure)
    else {
        return Ok(ManagerLoopDirective::Fail(
            failures
                .first()
                .map_or_else(|| "节点执行失败".to_string(), |f| f.error.clone()),
        ));
    };

    let primary = &failures[0];
    let outcome = invoke_manager_agent(
        engine,
        run,
        state,
        ManagerInvokeParams {
            snapshot,
            spec,
            trigger: ManagerTrigger::NodeFailed,
            failed_node: Some(primary),
            sibling_failures: &failures[1..],
            decrypted_env,
            workspace_dir,
            sandbox_container: sandbox.container_name.as_deref(),
            cancel,
            report_cache,
        },
    )
    .await;

    let (intervention_id, decision, usage) = match outcome {
        ManagerCallOutcome::Decided {
            intervention_id,
            decision,
            usage,
        } => (intervention_id, *decision, usage),
        ManagerCallOutcome::BudgetExhausted {
            fallback, reason, ..
        }
        | ManagerCallOutcome::ErrorFallback {
            fallback, reason, ..
        } => {
            if fallback == "human" {
                let status = create_manager_human_request(
                    engine,
                    run,
                    &primary.node_id,
                    InteractionPhase::During,
                    primary.attempt,
                    &reason,
                    &[],
                    None,
                    state,
                )
                .await?;
                return Ok(ManagerLoopDirective::Suspend(status));
            }
            return Ok(ManagerLoopDirective::Fail(reason));
        }
    };

    state.manager_interventions += 1;
    state.variables.insert(
        "_manager_interventions".to_string(),
        json!(state.manager_interventions),
    );
    if let Some(uri) = report_cache.storage_uri() {
        state
            .variables
            .insert("_manager_report_cache_uri".to_string(), json!(uri));
    }

    let target_id = decision
        .target_node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(primary.node_id.as_str())
        .to_string();

    apply_vars_patch(&mut state.variables, &decision.variables_patch);
    record_decision_completed(engine, intervention_id, &decision, None, &usage).await;
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.decided",
        json!({
            "intervention_id": intervention_id,
            "trigger_kind": "node_failed",
            "action": decision.action.as_str(),
            "target_node_id": target_id,
            "reason": decision.reason,
        }),
    )
    .await;

    match decision.action {
        ManagerDecisionAction::RetryNode => {
            apply_retry_node(engine, run.id, &target_id, &decision, state).await?;
            Ok(ManagerLoopDirective::ContinueLoop)
        }
        ManagerDecisionAction::JumpTo => {
            let _ = trigger_jump_back(
                engine.storage(),
                run.id,
                &snapshot.workflow,
                edges,
                state,
                &primary.node_id,
                &target_id,
                &decision.reason,
                json!([]),
                JumpRequestOptions {
                    source: Some(JumpTriggerSource::Manager),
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
            if decision.workspace_policy == WorkspaceJumpPolicy::RollbackGit {
                if let Some(sha) = find_git_head_sha(engine, run.id, state, &target_id).await {
                    state.variables.insert(
                        "_pending_git_rollback".to_string(),
                        json!({ "target_node_id": target_id, "git_head_sha": sha }),
                    );
                }
                apply_pending_git_rollback_if_needed(
                    engine.storage(),
                    run.id,
                    state,
                    workspace_dir,
                    sandbox,
                    decrypted_env,
                    cancel,
                )
                .await?;
                report_cache.resync_workspace_mirror().await;
            }
            Ok(ManagerLoopDirective::ContinueLoop)
        }
        ManagerDecisionAction::PassNode => {
            if !decision.route.is_empty()
                && let Some(t) = state.nodes.get_mut(&target_id)
            {
                let mut g = t.gate_result.clone().unwrap_or_default();
                g.route = decision.route.clone();
                t.gate_result = Some(g);
            }
            finalize_resumed_pass(
                engine,
                run.id,
                &target_id,
                edges,
                state,
                decision
                    .guidance
                    .as_deref()
                    .or(Some(decision.reason.as_str())),
                &format!("管理 Agent 放行: {}", decision.reason),
                BTreeMap::from([("passed_by_manager".to_string(), json!(true))]),
                BTreeMap::new(),
            )
            .await?;
            Ok(ManagerLoopDirective::ContinueLoop)
        }
        ManagerDecisionAction::AskHuman => {
            let prompt = decision
                .action_required
                .as_deref()
                .unwrap_or(&decision.reason);
            let status = create_manager_human_request(
                engine,
                run,
                &primary.node_id,
                InteractionPhase::During,
                primary.attempt,
                prompt,
                &decision.input_schema,
                None,
                state,
            )
            .await?;
            Ok(ManagerLoopDirective::Suspend(status))
        }
        ManagerDecisionAction::FailRun => {
            let msg = decision
                .summary
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map_or_else(
                    || format!("管理 Agent 判定终止: {}", decision.reason),
                    |s| format!("管理 Agent 判定终止: {} | {s}", decision.reason),
                );
            Ok(ManagerLoopDirective::Fail(msg))
        }
        _ => Ok(ManagerLoopDirective::Fail(primary.error.clone())),
    }
}

/// 在 DAG 主流程全部正常结束后激活管理 Agent 进行全量日志复盘并执行下一步决策。
#[allow(clippy::too_many_arguments)]
pub async fn handle_workflow_completion(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
    report_cache: &mut RunReportCache,
) -> Result<ManagerLoopDirective, EngineError> {
    let Some(spec) = snapshot
        .workflow
        .manager
        .as_ref()
        .filter(|m| m.enabled && m.on_workflow_complete)
    else {
        return Ok(ManagerLoopDirective::FinishSucceeded);
    };

    let outcome = invoke_manager_agent(
        engine,
        run,
        state,
        ManagerInvokeParams {
            snapshot,
            spec,
            trigger: ManagerTrigger::WorkflowCompleted,
            failed_node: None,
            sibling_failures: &[],
            decrypted_env,
            workspace_dir,
            sandbox_container: sandbox.container_name.as_deref(),
            cancel,
            report_cache,
        },
    )
    .await;

    let (intervention_id, decision, usage) = match outcome {
        ManagerCallOutcome::Decided {
            intervention_id,
            decision,
            usage,
        } => (intervention_id, *decision, usage),
        ManagerCallOutcome::BudgetExhausted { reason, .. } => {
            return Ok(ManagerLoopDirective::Fail(reason));
        }
        ManagerCallOutcome::ErrorFallback {
            fallback, reason, ..
        } => {
            if fallback == "ignore" {
                mark_completion_done(state);
                return Ok(ManagerLoopDirective::FinishSucceeded);
            }
            if fallback == "human" {
                let status = create_manager_human_request(
                    engine,
                    run,
                    MANAGER_NODE_ID,
                    InteractionPhase::After,
                    1,
                    &reason,
                    &[],
                    None,
                    state,
                )
                .await?;
                return Ok(ManagerLoopDirective::Suspend(status));
            }
            return Ok(ManagerLoopDirective::Fail(reason));
        }
    };

    apply_vars_patch(&mut state.variables, &decision.variables_patch);
    if let Some(sum) = &decision.summary {
        state
            .variables
            .insert("_manager_summary".to_string(), json!(sum));
    }
    if !decision.next_steps.is_empty() {
        state.variables.insert(
            "_manager_next_steps".to_string(),
            json!(decision.next_steps),
        );
    }

    let mut triggered_run_id = None;
    let directive = match decision.action {
        ManagerDecisionAction::Complete => {
            mark_completion_done(state);
            ManagerLoopDirective::FinishSucceeded
        }
        ManagerDecisionAction::TriggerWorkflow => {
            let next_key = decision
                .next_workflow_key
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            match trigger_downstream_workflow(engine, run, next_key, &decision.next_workflow_inputs)
                .await
            {
                Ok(child_id) => {
                    triggered_run_id = Some(child_id);
                    state
                        .variables
                        .insert("_manager_next_run_id".to_string(), json!(child_id));
                    emit_flow_event(
                        engine.storage(),
                        run.id,
                        Some(MANAGER_NODE_ID),
                        FlowEventCategory::Control,
                        "manager.workflow_triggered",
                        json!({
                            "intervention_id": intervention_id,
                            "next_workflow_key": next_key,
                            "triggered_run_id": child_id,
                        }),
                    )
                    .await;
                    mark_completion_done(state);
                    ManagerLoopDirective::FinishSucceeded
                }
                Err(err) => ManagerLoopDirective::Fail(format!(
                    "管理 Agent 触发下游工作流 `{next_key}` 失败: {err}"
                )),
            }
        }
        ManagerDecisionAction::AskHuman => {
            let prompt = decision
                .action_required
                .as_deref()
                .or(decision.summary.as_deref())
                .unwrap_or(&decision.reason);
            let status = create_manager_human_request(
                engine,
                run,
                MANAGER_NODE_ID,
                InteractionPhase::After,
                1,
                prompt,
                &decision.input_schema,
                None,
                state,
            )
            .await?;
            ManagerLoopDirective::Suspend(status)
        }
        ManagerDecisionAction::JumpTo => {
            let target_id = decision
                .target_node_id
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            state.manager_interventions += 1;
            state.variables.insert(
                "_manager_interventions".to_string(),
                json!(state.manager_interventions),
            );
            state.manager_completion_done = false;
            state.variables.remove("_manager_completion_approved");
            trigger_jump_back(
                engine.storage(),
                run.id,
                &snapshot.workflow,
                edges,
                state,
                target_id,
                target_id,
                &decision.reason,
                json!([]),
                JumpRequestOptions {
                    source: Some(JumpTriggerSource::Manager),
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
            ManagerLoopDirective::ContinueLoop
        }
        _ => {
            mark_completion_done(state);
            ManagerLoopDirective::FinishSucceeded
        }
    };

    record_decision_completed(engine, intervention_id, &decision, triggered_run_id, &usage).await;
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.decided",
        json!({
            "intervention_id": intervention_id,
            "trigger_kind": "workflow_completed",
            "action": decision.action.as_str(),
            "reason": decision.reason,
            "triggered_run_id": triggered_run_id,
        }),
    )
    .await;

    Ok(directive)
}
