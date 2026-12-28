#![deny(warnings)]
//! `flow-worker` —— 无状态执行面守护进程（严格隔离，不依赖 `flow-api`）。
//!
//! 职责：监听 PostgreSQL `LISTEN zhuye_flow_run_queued` 与兜底轮询、通过 `FOR UPDATE SKIP LOCKED`
//! 认领待调度 Run、按 generation 围栏续期租约、推进 `WorkflowEngine` 并触发到期 Cron 定时任务。

pub mod cron;
pub mod post_run;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use flow_domain::CredentialVault;
use flow_engine::{EngineConfig, WorkflowEngine};
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_storage::{
    PgEventBus, PgStorage, RUN_QUEUED_CHANNEL, RunRow, SANDBOX_OPS_CHANNEL, StorageConfig,
    WORKSPACE_OPS_CHANNEL,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// 执行面守护进程启动配置。
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub worker_id: String,
    pub database_url: String,
    pub artifact_root_dir: PathBuf,
    pub workspace_base: PathBuf,
    pub master_key: String,
    pub max_concurrent_runs: usize,
    pub lease_secs: i64,
}

async fn run_due_schedules(engine: &WorkflowEngine) {
    post_run::run_due_schedules_ext(engine).await;
}

async fn execute_claimed_run(
    engine: WorkflowEngine,
    run: RunRow,
    worker_id: String,
    lease_secs: i64,
    shutdown: CancellationToken,
) {
    let run_cancel = shutdown.child_token();
    let hb_cancel = run_cancel.clone();
    let hb_storage = engine.storage().clone();
    let hb_run_id = run.id;
    let hb_gen = run.execution_generation;
    let interval_secs = (lease_secs / 3).max(2) as u64;

    let hb_handle = tokio::spawn(async move {
        let mut lease_ticker = tokio::time::interval(Duration::from_secs(interval_secs));
        let mut ctrl_ticker = tokio::time::interval(Duration::from_millis(500));
        let mut last_renew_ok = std::time::Instant::now();
        lease_ticker.tick().await;
        ctrl_ticker.tick().await;
        loop {
            tokio::select! {
                _ = hb_cancel.cancelled() => break,
                _ = ctrl_ticker.tick() => {
                    if let Ok(Some(flags)) = hb_storage.runs().get_control_flags(hb_run_id).await
                        && (flags.cancel_requested
                            || (flags.pause_requested && flags.pause_mode == "immediate")
                            || (flags.has_pending_jump && flags.pause_mode == "immediate"))
                    {
                        tracing::info!(run_id = %hb_run_id, "收到立即取消/暂停/跳转控制信号，中断当前节点");
                        hb_cancel.cancel();
                        break;
                    }
                }
                _ = lease_ticker.tick() => {
                    match hb_storage.runs().renew_lease(hb_run_id, &worker_id, hb_gen, lease_secs).await {
                        Ok(true) => {
                            last_renew_ok = std::time::Instant::now();
                        }
                        Ok(false) => {
                            tracing::warn!(run_id = %hb_run_id, generation = hb_gen, "租约续期被围栏拒绝，取消本地任务");
                            hb_cancel.cancel();
                            break;
                        }
                        Err(err) => {
                            // 若数据库持续不可达超过租约时长，另一 Worker 可能已接管，必须主动中止防脑裂。
                            if last_renew_ok.elapsed() >= Duration::from_secs(lease_secs.max(1) as u64) {
                                tracing::error!(
                                    run_id = %hb_run_id,
                                    error = %err,
                                    "租约连续续期失败超过租约有效期，取消本地任务以防脑裂"
                                );
                                hb_cancel.cancel();
                                break;
                            }
                            tracing::warn!(run_id = %hb_run_id, error = %err, "租约续期遭遇短暂存储错误");
                        }
                    }
                }
            }
        }
    });

    match engine.execute_run(&run, run_cancel.clone()).await {
        Ok(outcome) => {
            post_run::handle_post_run(&engine, &run, &outcome).await;
            if let Some(issue_id) = run.issue_id {
                let next_issue_st = match outcome.status {
                    flow_protocol::RunStatus::Succeeded => Some("in_review"),
                    flow_protocol::RunStatus::Failed => Some("blocked"),
                    _ => None,
                };
                if let Some(st) = next_issue_st {
                    let _ = engine
                        .storage()
                        .issues()
                        .update(
                            issue_id,
                            None,
                            None,
                            Some(st),
                            None,
                            None,
                            None,
                            None,
                            None,
                            None,
                        )
                        .await;
                }
            }
            tracing::info!(
                run_id = %run.id,
                status = outcome.status.as_str(),
                error = ?outcome.error,
                "Run 调度周期完成"
            );
        }
        Err(err) => {
            tracing::error!(run_id = %run.id, error = %err, "Run 执行异常终止");
            // 读取最新持久化变量与用量，避免用认领时的陈旧快照覆盖运行期已写入的数据。
            let fresh = engine
                .storage()
                .runs()
                .get_by_id(run.id)
                .await
                .ok()
                .flatten();
            let vars = fresh.as_ref().map_or(&run.variables, |r| &r.variables);
            let usage = fresh
                .as_ref()
                .map_or(&run.usage_totals, |r| &r.usage_totals);
            let err_text = err.to_string();
            let _ = engine
                .storage()
                .runs()
                .finish_or_suspend_lease(
                    run.id,
                    &engine.config().worker_id,
                    run.execution_generation,
                    flow_protocol::RunStatus::Failed,
                    vars,
                    usage,
                    Some(&err_text),
                )
                .await;
            let fail_outcome = flow_engine::EngineOutcome {
                status: flow_protocol::RunStatus::Failed,
                usage: serde_json::from_value(usage.clone()).unwrap_or_default(),
                error: Some(err_text),
            };
            post_run::handle_post_run(&engine, &run, &fail_outcome).await;
            if let Some(issue_id) = run.issue_id {
                let _ = engine
                    .storage()
                    .issues()
                    .update(
                        issue_id,
                        None,
                        None,
                        Some("blocked"),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
            }
        }
    }

    run_cancel.cancel();
    let _ = hb_handle.await;
}

/// 启动执行面 Worker 守护循环（支持协作停机，便于测试与优雅退出）。
pub async fn run_worker_with_shutdown(
    cfg: WorkerConfig,
    shutdown: CancellationToken,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let storage = PgStorage::connect(&StorageConfig {
        database_url: cfg.database_url.clone(),
        artifact_root_dir: cfg.artifact_root_dir.clone(),
    })
    .await?;
    // 主密钥非法必须启动即失败，严禁静默降级为无凭据库导致后续节点误报。
    let key_ver = std::env::var("ZHUYE_FLOW_MASTER_KEY_VERSION")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .map_or(1, |v| v.max(1));
    let vault = Some(CredentialVault::from_passphrase_or_hex(
        &cfg.master_key,
        key_ver,
    )?);

    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: cfg.worker_id.clone(),
            workspace_base: cfg.workspace_base.clone(),
            vault,
            max_parallel_nodes: std::env::var("ZHUYE_FLOW_MAX_PARALLEL_NODES")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .map_or(4, |n| n.clamp(1, 64)),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );

    let mut wake_rx = PgEventBus::spawn_channel_listener(&cfg.database_url, RUN_QUEUED_CHANNEL)
        .await
        .ok();
    let mut sbx_rx = PgEventBus::spawn_channel_listener(&cfg.database_url, SANDBOX_OPS_CHANNEL)
        .await
        .ok();
    let mut ws_rx = PgEventBus::spawn_channel_listener(&cfg.database_url, WORKSPACE_OPS_CHANNEL)
        .await
        .ok();

    if let Err(err) = flow_engine::sandbox_reconcile::reconcile_pending_sandboxes(&engine).await {
        tracing::warn!(error = %err, "启动时沙盒对账遭遇错误");
    }

    let ws_engine = engine.clone();
    let ws_cancel = shutdown.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                _ = ws_cancel.cancelled() => break,
                _ = tick.tick() => {}
                _ = async {
                    if let Some(rx) = &mut ws_rx {
                        let _ = rx.recv().await;
                    } else {
                        futures_wait_pending().await;
                    }
                } => {}
            }
            if let Err(err) =
                flow_engine::workspace_ops::process_pending_workspace_ops(&ws_engine).await
            {
                tracing::warn!(error = %err, "后台工作区协同操作执行报错");
            }
        }
    });

    let mut console_rx =
        PgEventBus::spawn_channel_listener(&cfg.database_url, flow_storage::CONSOLE_IO_CHANNEL)
            .await
            .ok();
    let cons_engine = engine.clone();
    let cons_cancel = shutdown.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                _ = cons_cancel.cancelled() => break,
                _ = tick.tick() => {}
                _ = async {
                    if let Some(rx) = &mut console_rx {
                        let _ = rx.recv().await;
                    } else {
                        futures_wait_pending().await;
                    }
                } => {}
            }
            if let Err(err) =
                flow_engine::sandbox_console::process_pending_console_sessions(&cons_engine).await
            {
                tracing::warn!(error = %err, "后台沙箱控制台会话调度报错");
            }
        }
    });

    let sbx_engine = engine.clone();
    let sbx_cancel = shutdown.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        loop {
            tokio::select! {
                _ = sbx_cancel.cancelled() => break,
                _ = tick.tick() => {}
                _ = async {
                    if let Some(rx) = &mut sbx_rx {
                        let _ = rx.recv().await;
                    } else {
                        futures_wait_pending().await;
                    }
                } => {}
            }
            if let Ok(reclaimed) = sbx_engine
                .storage()
                .sandboxes()
                .reclaim_expired_busy_sandboxes()
                .await
                && reclaimed > 0
            {
                tracing::warn!(reclaimed, "已自动回收租约过期的卡死持久化沙箱");
            }
            if let Err(err) =
                flow_engine::sandbox_reconcile::reconcile_pending_sandboxes(&sbx_engine).await
            {
                tracing::warn!(error = %err, "后台沙盒运维与清理巡检报错");
            }
            if let Ok(idle) = sbx_engine
                .storage()
                .sandboxes()
                .list_idle_for_autostop()
                .await
            {
                for row in idle {
                    let _ = sbx_engine
                        .storage()
                        .sandboxes()
                        .request_status(row.id, flow_protocol::SandboxStatus::StopRequested)
                        .await;
                    let _ = sbx_engine
                        .storage()
                        .sandbox_events()
                        .append(
                            row.id,
                            None,
                            "sandbox.idle_autostop",
                            "info",
                            "达到空闲 TTL 自动请求停止",
                            serde_json::json!({}),
                        )
                        .await;
                }
            }
        }
    });

    let sched_engine = engine.clone();
    let sched_cancel = shutdown.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tokio::select! {
                _ = sched_cancel.cancelled() => break,
                _ = tick.tick() => {
                    run_due_schedules(&sched_engine).await;
                    if let Ok(woken) = sched_engine.storage().triage().wake_due_snoozed(None).await
                        && woken > 0
                    {
                        tracing::info!(woken, "已自动唤醒到期暂缓的分诊条目");
                    }
                }
            }
        }
    });

    let sem = Arc::new(Semaphore::new(cfg.max_concurrent_runs.max(1)));
    let lease_secs = cfg.lease_secs.max(15);
    let mut active_runs = tokio::task::JoinSet::new();
    tracing::info!(
        worker_id = %cfg.worker_id,
        max_concurrent_runs = cfg.max_concurrent_runs,
        "flow-worker 已就绪"
    );

    while !shutdown.is_cancelled() {
        while active_runs.try_join_next().is_some() {}
        let permit = tokio::select! {
            _ = shutdown.cancelled() => break,
            p = sem.clone().acquire_owned() => match p {
                Ok(p) => p,
                Err(_) => break,
            }
        };

        match storage
            .runs()
            .claim_next_run(&cfg.worker_id, lease_secs)
            .await
        {
            Ok(Some(run)) => {
                if let Err(err) = storage
                    .claim_evo()
                    .record_claim_decision(
                        run.project_id,
                        Some(run.id),
                        &cfg.worker_id,
                        "claimed",
                        "lease_acquired",
                        &serde_json::json!({ "generation": run.execution_generation }),
                    )
                    .await
                {
                    tracing::warn!(run_id = %run.id, error = %err, "记录认领漏斗决策失败");
                }
                let eng = engine.clone();
                let wid = cfg.worker_id.clone();
                let sd = shutdown.clone();
                active_runs.spawn(async move {
                    let _permit = permit;
                    execute_claimed_run(eng, run, wid, lease_secs, sd).await;
                });
                continue;
            }
            Ok(None) => {
                drop(permit);
            }
            Err(err) => {
                drop(permit);
                let st_evo = storage.clone();
                let wid_evo = cfg.worker_id.clone();
                let msg = err.to_string();
                tokio::spawn(async move {
                    let _ = st_evo
                        .claim_evo()
                        .record_claim_decision(
                            None,
                            None,
                            &wid_evo,
                            "error",
                            "claim_query_failed",
                            &serde_json::json!({ "error": msg }),
                        )
                        .await;
                });
                tracing::warn!(error = %err, "认领 Run 失败，稍后重试");
            }
        }

        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_millis(800)) => {}
            _ = async {
                if let Some(rx) = &mut wake_rx {
                    let _ = rx.recv().await;
                } else {
                    futures_wait_pending().await;
                }
            } => {}
        }
    }

    if !active_runs.is_empty() {
        tracing::info!(
            active = active_runs.len(),
            "收到停机信号，等待在途 Run 及 finally_nodes 协作收尾（最多 45 秒）"
        );
        let _ = tokio::time::timeout(Duration::from_secs(45), async {
            while active_runs.join_next().await.is_some() {}
        })
        .await;
    }

    Ok(())
}

async fn futures_wait_pending() {
    std::future::pending::<()>().await
}

/// 启动永驻 Worker 守护循环。
pub async fn run_worker(cfg: WorkerConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    run_worker_with_shutdown(cfg, CancellationToken::new()).await
}
