//! 动态滑动窗口并发节点派发器（从 `scheduler.rs` 拆分，消除波次队头阻塞并维持 ≤ 500 行预算）。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use flow_protocol::{
    EdgeSpec, FlowEventCategory, NodeRunStatus, NodeSpec, TokenUsage, WorkflowIr, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::json;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::manager_agent::FailedNodeContext;
use crate::node_exec::{SingleNodeOutcome, run_node_attempt};
use crate::report_cache::RunReportCache;
use crate::state::{RunRuntimeState, emit_flow_event, persist_node_run_full};
use crate::step::{process_joined_outcome, propagate_and_collect_ready};
use crate::{EngineError, WorkflowEngine};

/// 滑动窗口执行结果（供主循环处理检查点、围栏变量持久化与失败/暂停指令）。
pub(crate) struct WindowBatchResult {
    pub(crate) batch_failures: Vec<FailedNodeContext>,
    pub(crate) fatal_error: Option<String>,
}

/// 驱动一轮动态滑动并发窗口：每有在途节点完成即刻重算 `ready` 并补位，返工重置时立即协作取消兄弟任务。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_sliding_window(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    node_map: &HashMap<String, NodeSpec>,
    state: &mut RunRuntimeState,
    initial_ready: Vec<NodeSpec>,
    max_conc: usize,
    effective_budget: u64,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &std::path::Path,
    sandbox: &flow_nodes::ActiveSandbox,
    sandbox_pool: &crate::sandbox_pool::RunSandboxPool,
    cancel: &CancellationToken,
    node_cancel: &CancellationToken,
    depth: u8,
    debug_pinned_map: &BTreeMap<String, serde_json::Value>,
    mut report_cache: Option<&mut RunReportCache>,
) -> Result<WindowBatchResult, EngineError> {
    let mut pending_ready = initial_ready;
    let mut in_flight: BTreeSet<String> = BTreeSet::new();
    let batch_cancel = node_cancel.child_token();
    let mut join_set: JoinSet<(String, i32, Result<SingleNodeOutcome, EngineError>)> =
        JoinSet::new();
    let mut batch_reset_nodes: BTreeSet<String> = BTreeSet::new();
    let mut batch_failures: Vec<FailedNodeContext> = Vec::new();
    let mut fatal_error: Option<String> = None;

    loop {
        while in_flight.len() < max_conc && !batch_cancel.is_cancelled() && !cancel.is_cancelled() {
            let Some(node) = pending_ready.first().cloned() else {
                break;
            };
            pending_ready.remove(0);
            if in_flight.contains(&node.id) {
                continue;
            }
            if state.total_steps + 1 > effective_budget {
                fatal_error = Some(format!(
                    "工作流执行步数超出安全预算上限（max_budget={effective_budget}）"
                ));
                break;
            }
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

            in_flight.insert(node.id.clone());
            let nid = node.id.clone();
            if let Some(pv) = crate::roadmap_ops::lookup_pinned_output(debug_pinned_map, &node.id) {
                join_set.spawn(async move {
                    (
                        nid,
                        attempt,
                        Ok(crate::roadmap_ops::build_pinned_node_outcome(pv)),
                    )
                });
            } else {
                let eng = engine.clone();
                let run_clone = run.clone();
                let snap_clone = snapshot.clone();
                let vars_clone = state.variables.clone();
                let env_clone = decrypted_env.clone();
                let ws_clone = workspace_dir.to_path_buf();
                let pool_clone = sandbox_pool.clone();
                let _base_sbx = sandbox;
                let tok = batch_cancel.clone();

                join_set.spawn(async move {
                    let sbx_res = pool_clone.acquire_for_node(&node, &snap_clone, &tok).await;
                    let res = match sbx_res {
                        Ok((slot_sbx, _hash)) => {
                            run_node_attempt(
                                &eng,
                                &run_clone,
                                &snap_clone,
                                &node,
                                attempt,
                                &vars_clone,
                                &env_clone,
                                &ws_clone,
                                &slot_sbx,
                                &tok,
                                depth,
                            )
                            .await
                        }
                        Err(err) => Err(err),
                    };
                    (nid, attempt, res)
                });
            }
        }

        if fatal_error.is_some() {
            batch_cancel.cancel();
        }

        let Some(joined) = join_set.join_next().await else {
            break;
        };
        let (nid, attempt, res) = joined.map_err(|e| EngineError::Execution(e.to_string()))?;
        in_flight.remove(&nid);

        // 若立即暂停/异步跳转中断了本节点，将其落库为 Paused 而非永久 Cancelled。
        if cancel.is_cancelled()
            && let Ok(Some(flags)) = engine.storage().runs().get_control_flags(run.id).await
            && !flags.cancel_requested
            && (flags.pause_requested || flags.has_pending_jump)
            && matches!(&res, Ok(o) if o.status == NodeRunStatus::Cancelled)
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
            ir,
            edges,
            node_map,
            state,
            &mut batch_reset_nodes,
            nid,
            attempt,
            res,
            report_cache.as_deref_mut(),
        )
        .await?
        {
            batch_failures.push(fail_ctx);
        }

        // 同窗口有节点触发返工重置时立即通知兄弟任务协作取消，避免脏写覆盖回退状态。
        if batch_reset_nodes.len() > prev_reset_len {
            batch_cancel.cancel();
            pending_ready.clear();
        } else if fatal_error.is_none()
            && !batch_cancel.is_cancelled()
            && !cancel.is_cancelled()
            // 修复原因/依据：启用管理 Agent 且同窗口已有失败节点时，延后跳过传播，
            // 否则下游 on_success 节点会在管理 Agent 决定 pass_node/retry_node 前被永久标为 skipped。
            && (batch_failures.is_empty() || !ir.manager.as_ref().is_some_and(|m| m.enabled))
        {
            // 动态滑窗核心：每完成一个节点即检查控制标志，若无暂停/取消/跳转则重算就绪集合并过前置断点/交互门禁后立即补位。
            let ctrl_interrupted = matches!(
                engine.storage().runs().get_control_flags(run.id).await,
                Ok(Some(f)) if f.pause_requested || f.cancel_requested || f.has_pending_jump
            );
            if ctrl_interrupted {
                pending_ready.clear();
            } else if let Ok((newly_ready, prop_fatal)) = propagate_and_collect_ready(
                engine,
                run,
                ir,
                edges,
                state,
                report_cache.as_deref_mut(),
            )
            .await
            {
                if let Some(err) = prop_fatal {
                    fatal_error = Some(err);
                    batch_cancel.cancel();
                } else {
                    for cand in newly_ready {
                        if in_flight.contains(&cand.id)
                            || pending_ready.iter().any(|p| p.id == cand.id)
                        {
                            continue;
                        }
                        if !crate::interaction::check_before_interaction(
                            engine, run, ir, &cand, state,
                        )
                        .await?
                        {
                            pending_ready.push(cand);
                        }
                    }
                }
            }
        }
    }

    Ok(WindowBatchResult {
        batch_failures,
        fatal_error,
    })
}
