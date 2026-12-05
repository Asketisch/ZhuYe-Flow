#![deny(warnings)]
//! DAG 调度主循环：并发执行、协作暂停/取消、预算守卫与状态收口。

use std::collections::{BTreeMap, HashMap};

use chrono::Utc;
use flow_domain::{redact_json_value, resolve_effective_edges, worst_case_step_budget};
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    FlowEventCategory, NodeRunStatus, NodeSpec, RunStatus, TokenUsage, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::json;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::node_exec::{SingleNodeOutcome, run_node_attempt};
use crate::resume::{execute_finally_queue, reconcile_waiting_approvals};
use crate::state::{emit_flow_event, hydrate_state, persist_node_run};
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
    let max_budget = worst_case_step_budget(&ir).saturating_mul(3).max(8);

    let node_rows = engine.storage().runs().list_node_runs(run.id).await?;
    let approvals = engine.storage().approvals().list_by_run(run.id).await?;
    let mut state = hydrate_state(&ir, &edges, run, &node_rows, &approvals);

    let mut fatal_error =
        reconcile_waiting_approvals(engine, run, &ir, &edges, &approvals, &mut state).await?;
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
        if cancel.is_cancelled() {
            let db_run = engine.storage().runs().get_by_id(run.id).await?;
            if db_run.as_ref().is_some_and(|r| r.cancel_requested) {
                suspend_status = Some(RunStatus::Cancelled);
                break;
            }
            return Ok(EngineOutcome {
                status: RunStatus::Running,
                usage: state.usage_totals,
                error: Some("租约已失效或 Worker 正在关闭，安全让出执行权".to_string()),
            });
        }

        if let Some(latest_run) = engine.storage().runs().get_by_id(run.id).await? {
            if latest_run.cancel_requested {
                suspend_status = Some(RunStatus::Cancelled);
                break;
            }
            if latest_run.pause_requested {
                suspend_status = Some(RunStatus::Paused);
                break;
            }
        }

        let (ready_nodes, prep_err) =
            propagate_and_collect_ready(engine, run, &ir, &edges, &mut state).await?;
        if let Some(err) = prep_err {
            fatal_error = Some(err);
            break;
        }

        if ready_nodes.is_empty() {
            if state
                .nodes
                .values()
                .any(|t| t.status == NodeRunStatus::WaitingApproval)
            {
                suspend_status = Some(RunStatus::WaitingApproval);
            }
            break;
        }

        let max_conc = engine.config().max_parallel_nodes.max(1);
        let batch: Vec<NodeSpec> = ready_nodes.into_iter().take(max_conc).collect();

        if state.total_steps + batch.len() as u64 > max_budget {
            fatal_error = Some(format!(
                "工作流执行步数超出安全预算上限（max_budget={max_budget}）"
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
            tracker.attempt += 1;
            tracker.exec_count += 1;
            tracker.status = NodeRunStatus::Running;
            state.total_steps += 1;

            let attempt = tracker.attempt;
            let rework_count = tracker.rework_count;
            persist_node_run(
                engine.storage(),
                run.id,
                &node.id,
                attempt,
                rework_count,
                NodeRunStatus::Running,
                false,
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

        while let Some(joined) = join_set.join_next().await {
            let (nid, attempt, res) = joined.map_err(|e| EngineError::Execution(e.to_string()))?;
            if let Some(err) = process_joined_outcome(
                engine, run, &ir, &edges, &node_map, &mut state, nid, attempt, res,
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
        && matches!(suspend, RunStatus::Paused | RunStatus::WaitingApproval)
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
