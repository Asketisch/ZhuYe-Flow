#![deny(warnings)]
//! DAG 调度主循环：并发执行、优雅/立即暂停、运行期断点、动态跳转前置节点与预算守卫。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use flow_domain::{redact_json_value, resolve_effective_edges, worst_case_step_budget};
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
use crate::node_exec::{SingleNodeOutcome, run_node_attempt};
use crate::reconcile::{handle_cancelled_or_yield, reconcile_waiting_interactions};
use crate::resume::execute_finally_queue;
use crate::rework::{apply_pending_git_rollback_if_needed, consume_pending_jump};
use crate::state::{emit_flow_event, hydrate_state, persist_node_run_full};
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

    let mut fatal_error =
        reconcile_waiting_interactions(engine, run, &ir, &edges, &approvals, &mut state).await?;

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

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Lifecycle,
        "run.resumed_or_started",
        json!({
            "worker_id": engine.config().worker_id,
            "generation": run.execution_generation,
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

        let (candidates, prep_err) =
            propagate_and_collect_ready(engine, run, &ir, &edges, &mut state).await?;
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
            if state
                .nodes
                .values()
                .any(|t| t.status == NodeRunStatus::WaitingInput)
            {
                suspend_status = Some(RunStatus::WaitingInput);
            } else if state
                .nodes
                .values()
                .any(|t| t.status == NodeRunStatus::WaitingApproval)
            {
                suspend_status = Some(RunStatus::WaitingApproval);
            } else if state
                .nodes
                .values()
                .any(|t| t.status == NodeRunStatus::Paused)
            {
                suspend_status = Some(RunStatus::Paused);
            }
            break;
        }

        let max_conc = engine.config().max_parallel_nodes.max(1);
        let batch: Vec<NodeSpec> = ready_nodes.into_iter().take(max_conc).collect();

        let effective_budget = base_budget
            .saturating_add(
                state
                    .manual_jump_count
                    .saturating_mul(ir.nodes.len() as u64 + 4),
            )
            .min(500);
        if state.total_steps + batch.len() as u64 > effective_budget {
            fatal_error = Some(format!(
                "工作流执行步数超出安全预算上限（max_budget={effective_budget}）"
            ));
            break;
        }

        let mut join_set: JoinSet<(String, i32, Result<SingleNodeOutcome, EngineError>)> =
            JoinSet::new();

        for node in batch {
            let tracker = state.nodes.entry(node.id.clone()).or_default();
            if let Some(max_runs) = node.policy.max_runs
                && tracker.exec_count >= max_runs
            {
                fatal_error = Some(format!(
                    "节点 `{}` 执行次数达到上限 max_runs={max_runs}",
                    node.id
                ));
                break;
            }
            if !tracker.attempt_reserved {
                tracker.attempt += 1;
            }
            tracker.attempt_reserved = false;
            tracker.exec_count += 1;
            tracker.status = NodeRunStatus::Running;
            tracker.interaction_phase = None;
            state.total_steps += 1;

            let attempt = tracker.attempt;
            let rework_count = tracker.rework_count;
            let git_sha_ref = tracker.git_head_sha.clone();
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
                Some(Utc::now()),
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

            let eng = engine.clone();
            let run_clone = run.clone();
            let snap_clone = snapshot.clone();
            let vars_clone = state.variables.clone();
            let env_clone = decrypted_env.clone();
            let ws_clone = workspace_dir.clone();
            let sbx_clone = sandbox.clone();
            let tok = node_cancel.clone();
            let nid = node.id.clone();

            join_set.spawn(async move {
                let res = run_node_attempt(
                    &eng,
                    &run_clone,
                    &snap_clone,
                    &node,
                    attempt,
                    &vars_clone,
                    &env_clone,
                    &ws_clone,
                    &sbx_clone,
                    &tok,
                    depth,
                )
                .await;
                (nid, attempt, res)
            });
        }

        if fatal_error.is_some() {
            join_set.abort_all();
            break;
        }

        let mut batch_reset_nodes: BTreeSet<String> = BTreeSet::new();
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
            if let Some(err) = process_joined_outcome(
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
            )
            .await?
                && fatal_error.is_none()
            {
                fatal_error = Some(err);
            }
        }

        let vars_json = redact_json_value(&json!(state.variables));
        let usage_json = json!(state.usage_totals);
        engine
            .storage()
            .runs()
            .update_runtime_vars(run.id, &vars_json, &usage_json)
            .await?;
    }

    if let Some(suspend) = suspend_status
        && matches!(
            suspend,
            RunStatus::Paused | RunStatus::WaitingInput | RunStatus::WaitingApproval
        )
    {
        let vars_json = redact_json_value(&json!(state.variables));
        let usage_json = json!(state.usage_totals);
        engine
            .storage()
            .runs()
            .finish_or_suspend_lease(
                run.id,
                &engine.config().worker_id,
                run.execution_generation,
                suspend,
                &vars_json,
                &usage_json,
                None,
            )
            .await?;
        emit_flow_event(
            engine.storage(),
            run.id,
            None,
            FlowEventCategory::Control,
            &format!("run.{}", suspend.as_str()),
            json!({}),
        )
        .await;
        return Ok(EngineOutcome {
            status: suspend,
            usage: state.usage_totals,
            error: None,
        });
    }

    let final_status = if suspend_status == Some(RunStatus::Cancelled) {
        RunStatus::Cancelled
    } else if fatal_error.is_some() {
        RunStatus::Failed
    } else {
        RunStatus::Succeeded
    };

    let main_node_status = match final_status {
        RunStatus::Succeeded => NodeRunStatus::Succeeded,
        RunStatus::Cancelled => NodeRunStatus::Cancelled,
        _ => NodeRunStatus::Failed,
    };

    if let Some(ferr) = execute_finally_queue(
        engine,
        run,
        &snapshot,
        &mut state,
        &decrypted_env,
        &workspace_dir,
        &sandbox,
        &cancel,
        depth,
        main_node_status,
    )
    .await
        && fatal_error.is_none()
        && final_status == RunStatus::Succeeded
    {
        fatal_error = Some(ferr);
    }

    let resolved_final = if fatal_error.is_some() && final_status == RunStatus::Succeeded {
        RunStatus::Failed
    } else {
        final_status
    };

    if resolved_final == RunStatus::Succeeded {
        crate::preview_archive::archive_run_preview_if_enabled(
            engine.storage(),
            run,
            &snapshot,
            &workspace_dir,
        )
        .await;
    }

    let vars_json = redact_json_value(&json!(state.variables));
    let usage_json = json!(state.usage_totals);
    let updated = engine
        .storage()
        .runs()
        .finish_or_suspend_lease(
            run.id,
            &engine.config().worker_id,
            run.execution_generation,
            resolved_final,
            &vars_json,
            &usage_json,
            fatal_error.as_deref(),
        )
        .await?;

    if updated {
        emit_flow_event(
            engine.storage(),
            run.id,
            None,
            FlowEventCategory::Lifecycle,
            "run.finished",
            json!({
                "status": resolved_final.as_str(),
                "error": fatal_error,
                "usage": state.usage_totals,
            }),
        )
        .await;
    }

    Ok(EngineOutcome {
        status: resolved_final,
        usage: state.usage_totals,
        error: fatal_error,
    })
}
