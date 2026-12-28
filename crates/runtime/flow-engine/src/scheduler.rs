#![deny(warnings)]
//! DAG 调度主循环：并发执行、优雅/立即暂停、运行期断点、动态跳转前置节点与预算守卫。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use flow_domain::{resolve_effective_edges, worst_case_step_budget};
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    FlowEventCategory, NodeRunStatus, NodeSpec, PendingJumpSpec, RunStatus, RuntimeBreakpoints,
    TokenUsage, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::json;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::interaction::check_before_interaction;
use crate::manager_actions::{
    ManagerLoopDirective, handle_batch_failure, handle_workflow_completion,
};
use crate::manager_agent::FailedNodeContext;
use crate::node_exec::{SingleNodeOutcome, run_node_attempt};
use crate::reconcile::{handle_cancelled_or_yield, reconcile_waiting_interactions};
use crate::report_cache::RunReportCache;
use crate::resume::finalize_run_outcome;
use crate::rework::{apply_pending_git_rollback_if_needed, consume_pending_jump};
use crate::state::{
    emit_flow_event, hydrate_state, persist_fenced_runtime_vars, persist_node_run_full,
};
use crate::step::{process_joined_outcome, propagate_and_collect_ready};
use crate::{EngineError, EngineOutcome, WorkflowEngine};

/// 运行持久化 DAG 调度主循环。
#[allow(clippy::too_many_arguments)]
pub async fn run_scheduler_loop(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: WorkflowSnapshot,
    decrypted_env: BTreeMap<String, String>,
    workspace_dir: std::path::PathBuf,
    sandbox: ActiveSandbox,
    cancel: CancellationToken,
    depth: u8,
) -> Result<EngineOutcome, EngineError> {
    let ir = snapshot.workflow.clone();
    let edges = resolve_effective_edges(&ir);
    let node_map: HashMap<String, NodeSpec> =
        ir.nodes.iter().map(|n| (n.id.clone(), n.clone())).collect();
    let base_budget = worst_case_step_budget(&ir).saturating_mul(3).max(8);

    let node_rows = engine.storage().runs().list_node_runs(run.id).await?;
    let approvals = engine.storage().approvals().list_by_run(run.id).await?;
    let mut state = hydrate_state(&ir, &edges, run, &node_rows, &approvals);
    let mut report_cache = if let Some(mgr) = ir.manager.as_ref().filter(|m| m.enabled) {
        let uri_hint = state
            .variables
            .get("_manager_report_cache_uri")
            .and_then(|v| v.as_str());
        Some(
            RunReportCache::hydrate_or_new(
                engine.storage(),
                run.id,
                &workspace_dir,
                uri_hint,
                mgr.max_entry_log_chars,
            )
            .await,
        )
    } else {
        None
    };

    let mut fatal_error = reconcile_waiting_interactions(
        engine,
        run,
        &ir,
        &edges,
        &approvals,
        &mut state,
        report_cache.as_mut(),
    )
    .await?;

    if fatal_error.is_none()
        && let Some(raw_pj) = &run.pending_jump
        && let Ok(pj) = serde_json::from_value::<PendingJumpSpec>(raw_pj.clone())
    {
        consume_pending_jump(engine.storage(), run.id, &ir, &edges, &mut state, pj).await?;
    }

    if fatal_error.is_none() {
        apply_pending_git_rollback_if_needed(
            engine.storage(),
            run.id,
            &mut state,
            &workspace_dir,
            &sandbox,
            &decrypted_env,
            &cancel,
        )
        .await?;
    }

    let mut suspend_status: Option<RunStatus> = None;
    let (debug_target_node, debug_pinned_map, mut superstep_seq) =
        crate::roadmap_ops::prepare_run_roadmap_guards(engine.storage(), run, &snapshot).await?;

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Lifecycle,
        "run.resumed_or_started",
        json!({
            "worker_id": engine.config().worker_id,
            "generation": run.execution_generation,
            "debug_target_node": debug_target_node,
        }),
    )
    .await;

    let node_cancel = cancel.child_token();

    while fatal_error.is_none() {
        if let Some(err) = handle_cancelled_or_yield(
            engine,
            run,
            &ir,
            &edges,
            &mut state,
            &cancel,
            &mut suspend_status,
        )
        .await?
        {
            return Ok(err);
        }
        if suspend_status.is_some() {
            break;
        }

        if let Some(latest_run) = engine.storage().runs().get_by_id(run.id).await? {
            if let Ok(bp) =
                serde_json::from_value::<RuntimeBreakpoints>(latest_run.runtime_breakpoints.clone())
            {
                state.runtime_breakpoints = bp;
            }
            if latest_run.cancel_requested {
                suspend_status = Some(RunStatus::Cancelled);
                break;
            }
            if let Some(raw_pj) = &latest_run.pending_jump
                && let Ok(pj) = serde_json::from_value::<PendingJumpSpec>(raw_pj.clone())
            {
                consume_pending_jump(engine.storage(), run.id, &ir, &edges, &mut state, pj).await?;
                apply_pending_git_rollback_if_needed(
                    engine.storage(),
                    run.id,
                    &mut state,
                    &workspace_dir,
                    &sandbox,
                    &decrypted_env,
                    &cancel,
                )
                .await?;
                continue;
            }
            if latest_run.pause_requested {
                suspend_status = Some(RunStatus::Paused);
                break;
            }
        }

        let (candidates, prep_err) = propagate_and_collect_ready(
            engine,
            run,
            &ir,
            &edges,
            &mut state,
            report_cache.as_mut(),
        )
        .await?;
        if let Some(err) = prep_err {
            fatal_error = Some(err);
            break;
        }

        let mut ready_nodes = Vec::with_capacity(candidates.len());
        for node in candidates {
            if !check_before_interaction(engine, run, &ir, &node, &mut state).await? {
                ready_nodes.push(node);
            }
        }

        if ready_nodes.is_empty() {
            let has_st = |target: NodeRunStatus| state.nodes.values().any(|t| t.status == target);
            if has_st(NodeRunStatus::WaitingInput) {
                suspend_status = Some(RunStatus::WaitingInput);
            } else if has_st(NodeRunStatus::WaitingApproval) {
                suspend_status = Some(RunStatus::WaitingApproval);
            } else if has_st(NodeRunStatus::WaitingCapability) {
                suspend_status = Some(RunStatus::WaitingCapability);
            } else if has_st(NodeRunStatus::Paused) {
                suspend_status = Some(RunStatus::Paused);
            } else if let Some(pending_st) = state
                .variables
                .get("_manager_pending_human")
                .and_then(|v| v.as_str())
            {
                suspend_status = Some(if pending_st == "waiting_input" {
                    RunStatus::WaitingInput
                } else {
                    RunStatus::WaitingApproval
                });
            } else if !state.manager_completion_done
                && let Some(cache) = report_cache.as_mut()
                && ir
                    .manager
                    .as_ref()
                    .is_some_and(|m| m.enabled && m.on_workflow_complete)
            {
                match handle_workflow_completion(
                    engine,
                    run,
                    &snapshot,
                    &edges,
                    &mut state,
                    &decrypted_env,
                    &workspace_dir,
                    &sandbox,
                    &cancel,
                    cache,
                )
                .await?
                {
                    ManagerLoopDirective::ContinueLoop => {
                        if let Some(yield_out) =
                            persist_fenced_runtime_vars(engine, run, &state).await?
                        {
                            return Ok(yield_out);
                        }
                        continue;
                    }
                    ManagerLoopDirective::Suspend(st) => suspend_status = Some(st),
                    ManagerLoopDirective::Fail(err) => fatal_error = Some(err),
                    ManagerLoopDirective::FinishSucceeded => {}
                }
            }
            break;
        }

        let max_conc = engine.config().max_parallel_nodes.max(1);
        let batch: Vec<NodeSpec> = ready_nodes.into_iter().take(max_conc).collect();

        let effective_budget = base_budget
            .saturating_add(
                state
                    .manual_jump_count
                    .saturating_add(u64::from(state.manager_interventions))
                    .saturating_mul(ir.nodes.len() as u64 + 4),
            )
            .min(500);
        if state.total_steps + batch.len() as u64 > effective_budget {
            fatal_error = Some(format!(
                "工作流执行步数超出安全预算上限（max_budget={effective_budget}）"
            ));
            break;
        }

        // 启动批次前统一检查所有节点 max_runs，防止先落库 Running 再中断留下僵死节点。
        for node in &batch {
            let exec_count = state.nodes.get(&node.id).map_or(0, |t| t.exec_count);
            if let Some(max_runs) = node.policy.max_runs
                && exec_count >= max_runs
            {
                fatal_error = Some(format!(
                    "节点 `{}` 执行次数达到上限 max_runs={max_runs}",
                    node.id
                ));
                break;
            }
        }
        if fatal_error.is_some() {
            break;
        }

        let batch_cancel = node_cancel.child_token();
        let mut join_set: JoinSet<(String, i32, Result<SingleNodeOutcome, EngineError>)> =
            JoinSet::new();

        for node in batch {
            let tracker = state.nodes.entry(node.id.clone()).or_default();
            if !tracker.attempt_reserved {
                tracker.attempt += 1;
            }
            tracker.attempt_reserved = false;
            tracker.exec_count += 1;
            tracker.status = NodeRunStatus::Running;
            tracker.interaction_phase = None;
            tracker.started_at = Some(Utc::now());
            state.total_steps += 1;

            let attempt = tracker.attempt;
            let rework_count = tracker.rework_count;
            let git_sha_ref = tracker.git_head_sha.clone();
            let started_at = tracker.started_at;
            persist_node_run_full(
                engine.storage(),
                run.id,
                &node.id,
                attempt,
                rework_count,
                NodeRunStatus::Running,
                false,
                None,
                git_sha_ref.as_deref(),
                &BTreeMap::new(),
                None,
                None,
                &TokenUsage::default(),
                None,
                started_at,
                None,
            )
            .await?;

            emit_flow_event(
                engine.storage(),
                run.id,
                Some(&node.id),
                FlowEventCategory::Lifecycle,
                "node.started",
                json!({ "attempt": attempt, "rework_count": rework_count }),
            )
            .await;

            let pinned_val = crate::roadmap_ops::lookup_pinned_output(&debug_pinned_map, &node.id);
            let nid = node.id.clone();
            if let Some(pv) = pinned_val {
                join_set.spawn(async move {
                    (
                        nid,
                        attempt,
                        Ok(crate::roadmap_ops::build_pinned_node_outcome(pv)),
                    )
                });
            } else {
                let (eng, run_c, snap_c, vars_c, env_c, ws_c, sbx_c, tok) = (
                    engine.clone(),
                    run.clone(),
                    snapshot.clone(),
                    state.variables.clone(),
                    decrypted_env.clone(),
                    workspace_dir.clone(),
                    sandbox.clone(),
                    batch_cancel.clone(),
                );
                join_set.spawn(async move {
                    let res = run_node_attempt(
                        &eng, &run_c, &snap_c, &node, attempt, &vars_c, &env_c, &ws_c, &sbx_c,
                        &tok, depth,
                    )
                    .await;
                    (nid, attempt, res)
                });
            }
        }

        let mut batch_reset_nodes: BTreeSet<String> = BTreeSet::new();
        let mut batch_failures: Vec<FailedNodeContext> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            let (nid, attempt, res) = joined.map_err(|e| EngineError::Execution(e.to_string()))?;
            // 若立即暂停/异步跳转中断了本节点，将其落库为 Paused 而非永久 Cancelled
            if cancel.is_cancelled()
                && let Ok(Some(flags)) = engine.storage().runs().get_control_flags(run.id).await
                && !flags.cancel_requested
                && (flags.pause_requested || flags.has_pending_jump)
                && matches!(
                    &res,
                    Ok(o) if o.status == NodeRunStatus::Cancelled
                )
            {
                let tracker = state.nodes.entry(nid.clone()).or_default();
                tracker.status = NodeRunStatus::Paused;
                tracker.interaction_phase = None;
                let _ = persist_node_run_full(
                    engine.storage(),
                    run.id,
                    &nid,
                    attempt,
                    tracker.rework_count,
                    NodeRunStatus::Paused,
                    false,
                    None,
                    tracker.git_head_sha.as_deref(),
                    &BTreeMap::new(),
                    None,
                    None,
                    &TokenUsage::default(),
                    None,
                    None,
                    None,
                )
                .await;
                continue;
            }
            let prev_reset_len = batch_reset_nodes.len();
            if let Some(fail_ctx) = process_joined_outcome(
                engine,
                run,
                &ir,
                &edges,
                &node_map,
                &mut state,
                &mut batch_reset_nodes,
                nid,
                attempt,
                res,
                report_cache.as_mut(),
            )
            .await?
            {
                batch_failures.push(fail_ctx);
            }
            // 同批次有节点触发返工重置时立即通知兄弟任务协作取消，避免脏写覆盖回退状态。
            if batch_reset_nodes.len() > prev_reset_len {
                batch_cancel.cancel();
            }
        }

        if let Some(cache) = report_cache.as_ref()
            && let Some(uri) = cache.storage_uri()
        {
            state
                .variables
                .insert("_manager_report_cache_uri".to_string(), json!(uri));
        }

        if !batch_failures.is_empty() {
            if let Some(cache) = report_cache.as_mut() {
                match handle_batch_failure(
                    engine,
                    run,
                    &snapshot,
                    &edges,
                    &mut state,
                    &batch_failures,
                    &decrypted_env,
                    &workspace_dir,
                    &sandbox,
                    &cancel,
                    cache,
                )
                .await?
                {
                    ManagerLoopDirective::ContinueLoop => {}
                    ManagerLoopDirective::Suspend(st) => suspend_status = Some(st),
                    ManagerLoopDirective::Fail(err) => fatal_error = Some(err),
                    ManagerLoopDirective::FinishSucceeded => {}
                }
            } else {
                fatal_error = Some(batch_failures[0].error.clone());
            }
        }

        let done_nodes: BTreeSet<String> = state
            .nodes
            .iter()
            .filter(|(_, t)| t.status == NodeRunStatus::Succeeded)
            .map(|(id, _)| id.clone())
            .collect();
        crate::roadmap_ops::maybe_record_step_checkpoint(
            engine,
            run.id,
            &state.variables,
            state.total_steps as i32,
            &done_nodes,
        )
        .await;
        if let Some(yield_out) = persist_fenced_runtime_vars(engine, run, &state).await? {
            return Ok(yield_out);
        }
        if crate::roadmap_ops::after_batch_checkpoint_and_debug_stop(
            engine,
            run.id,
            &mut superstep_seq,
            debug_target_node.as_deref(),
            &state,
        )
        .await
        {
            break;
        }
        if suspend_status.is_some() {
            break;
        }
    }

    finalize_run_outcome(
        engine,
        run,
        &snapshot,
        &mut state,
        &decrypted_env,
        &workspace_dir,
        &sandbox,
        &cancel,
        depth,
        suspend_status,
        fatal_error,
    )
    .await
}
