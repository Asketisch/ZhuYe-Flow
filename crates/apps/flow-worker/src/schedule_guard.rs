#![deny(warnings)]
//! Worker 定时任务守卫执行器：临时截止时间收口、零 Token 前置检测脚本与错误分级退避记账。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use chrono::Utc;
use flow_domain::schedule_guard::{
    CHECK_SCRIPT_TIMEOUT_SECS, MAX_CHECK_SCRIPT_OUTPUT_BYTES, ScheduleFailureKind,
    compute_failure_streak_outcome, should_skip_wake_from_output, validate_check_script_name,
};
use flow_engine::WorkflowEngine;
use flow_storage::ScheduleExtRow;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// 扫描所有到达 `ends_at` 的临时定时任务：幂等暂停、取消未启动排队 Run（零 LLM 消耗）。
pub async fn sweep_cutoff_schedules(engine: &WorkflowEngine) {
    let storage = engine.storage();
    let due = match storage.schedules_ext().list_cutoff_due(50).await {
        Ok(items) => items,
        Err(err) => {
            tracing::warn!(error = %err, "扫描到期截止定时任务失败");
            return;
        }
    };
    for sched in due {
        let ended = match storage
            .schedules_ext()
            .mark_schedule_ended(sched.id, "cutoff")
            .await
        {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(err) => {
                tracing::warn!(schedule_id = %sched.id, error = %err, "标记临时定时任务截止失败");
                continue;
            }
        };
        let cancelled = storage
            .schedules_ext()
            .cancel_queued_runs_for_workflow(ended.workflow_id, ended.project_id)
            .await
            .unwrap_or(0);
        let _ = storage
            .schedules_ext()
            .record_execution(
                ended.id,
                ended.project_id,
                None,
                &ended.task_mode,
                "skipped",
                "已到达临时定时任务截止时间 ends_at，自动暂停",
                &format!("已自动取消 {cancelled} 条尚未执行的排队 Run"),
                "none",
            )
            .await;
        tracing::info!(schedule_id = %ended.id, cancelled_runs = cancelled, "临时定时任务已到达截止时间并收口");
    }
}

/// 解析白名单前置检测脚本目录（禁止跟随符号链接逃逸出根目录）。
fn resolve_script_dir(engine: &WorkflowEngine, project_id: uuid::Uuid) -> PathBuf {
    if let Ok(base) = std::env::var("ZHUYE_FLOW_CHECK_SCRIPTS_DIR")
        && !base.trim().is_empty()
    {
        return PathBuf::from(base.trim()).join(project_id.to_string());
    }
    engine
        .config()
        .workspace_base
        .join("check_scripts")
        .join(project_id.to_string())
}

/// 在受限最小环境中无 Shell 执行前置检测脚本；返回 `true` 表示跳过本次模型唤醒。
///
/// 防御原因：
/// 1. 仅允许纯文件名且规范化后仍在项目脚本目录内，阻止路径穿越与符号链接逃逸；
/// 2. 未显式启用 `ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1` 时默认 fail-closed 跳过脚本执行（安全回退为正常唤醒），
///    遵守平台宿主机未沙箱隔离红线；
/// 3. 任何非零退出、超时、输出超限或解析异常一律返回 `false`（回退唤醒），不漏报真实变更。
pub async fn evaluate_check_script(engine: &WorkflowEngine, sched: &ScheduleExtRow) -> bool {
    let Some(raw_name) = sched
        .check_script
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Ok(script_name) = validate_check_script_name(raw_name) else {
        tracing::warn!(schedule_id = %sched.id, script = raw_name, "前置检测脚本名非法，回退为正常唤醒");
        return false;
    };
    let allow_host_exec = std::env::var("ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC")
        .is_ok_and(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"));
    if !allow_host_exec {
        tracing::warn!(
            schedule_id = %sched.id,
            script = %script_name,
            "宿主机未启用沙箱外脚本执行，跳过前置 check_script 并正常唤醒"
        );
        return false;
    }

    let base_dir = resolve_script_dir(engine, sched.project_id);
    let Ok(canon_base) = tokio::fs::canonicalize(&base_dir).await else {
        tracing::debug!(schedule_id = %sched.id, dir = %base_dir.display(), "前置脚本目录不存在，回退唤醒");
        return false;
    };
    let candidate = canon_base.join(&script_name);
    let Ok(canon_target) = tokio::fs::canonicalize(&candidate).await else {
        tracing::warn!(schedule_id = %sched.id, path = %candidate.display(), "前置脚本文件不存在，回退唤醒");
        return false;
    };
    if !is_contained_in(&canon_target, &canon_base) {
        tracing::warn!(schedule_id = %sched.id, path = %canon_target.display(), "前置脚本符号链接越界，拒绝执行");
        return false;
    }

    let mut cmd = Command::new(&canon_target);
    cmd.current_dir(&canon_base)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for key in ["PATH", "LANG", "LC_ALL", "TZ", "HOME"] {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
    cmd.env("ZHUYE_FLOW_PROJECT_ID", sched.project_id.to_string())
        .env("ZHUYE_FLOW_SCHEDULE_ID", sched.id.to_string());

    let Ok(mut child) = cmd.spawn() else {
        tracing::warn!(schedule_id = %sched.id, script = %script_name, "启动前置检测脚本失败，回退唤醒");
        return false;
    };

    let stdout_pipe = child.stdout.take();
    let work = async {
        let mut buf = Vec::with_capacity(4096);
        if let Some(mut pipe) = stdout_pipe {
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let remain = MAX_CHECK_SCRIPT_OUTPUT_BYTES.saturating_sub(buf.len());
                        if n > remain {
                            buf.extend_from_slice(&chunk[..remain]);
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
        }
        let status = child.wait().await.ok()?;
        Some((status, String::from_utf8_lossy(&buf).into_owned()))
    };

    match tokio::time::timeout(Duration::from_secs(CHECK_SCRIPT_TIMEOUT_SECS), work).await {
        Ok(Some((status, stdout))) if status.success() => should_skip_wake_from_output(&stdout),
        _ => {
            tracing::warn!(schedule_id = %sched.id, script = %script_name, "前置检测脚本异常或超时，回退唤醒");
            false
        }
    }
}

fn is_contained_in(path: &Path, base: &Path) -> bool {
    path.starts_with(base) && path != base
}

/// 在定时任务执行失败后更新分级退避与自动暂停状态。
pub async fn record_schedule_failure(
    engine: &WorkflowEngine,
    sched: &ScheduleExtRow,
    err_message: &str,
) {
    let storage = engine.storage();
    let kind = ScheduleFailureKind::classify(err_message);
    let first_failure_at = storage
        .schedules_ext()
        .earliest_recent_failure_at(sched.id, sched.failure_streak)
        .await
        .ok()
        .flatten();
    let outcome =
        compute_failure_streak_outcome(sched.failure_streak, kind, Utc::now(), first_failure_at);
    if let Err(err) = storage
        .schedules_ext()
        .apply_failure_streak(
            sched.id,
            outcome.next_streak,
            outcome.failure_kind.as_str(),
            outcome.backoff_until,
            outcome.should_pause,
            outcome.paused_reason.as_deref(),
        )
        .await
    {
        tracing::warn!(schedule_id = %sched.id, error = %err, "更新定时任务失败连击状态失败");
    }
}

/// 在定时任务成功执行后清零连击状态。
pub async fn record_schedule_success(engine: &WorkflowEngine, schedule_id: uuid::Uuid) {
    let _ = engine
        .storage()
        .schedules_ext()
        .reset_failure_streak(schedule_id)
        .await;
}

/// 调度到期的扩展定时任务（同时支持 `workflow` 与 `ai_prompt` 免工作流直达模式）。
pub async fn run_due_schedules_ext(engine: &WorkflowEngine) {
    let storage = engine.storage();
    for _ in 0..50 {
        let claimed = storage
            .schedules_ext()
            .claim_next_due_schedule(|expr| {
                crate::cron::next_cron_occurrence(expr, Utc::now())
                    .unwrap_or_else(|_| Utc::now() + chrono::Duration::hours(1))
            })
            .await;
        match claimed {
            Ok(Some(sched)) => execute_single_schedule(engine, &sched).await,
            Ok(None) => break,
            Err(err) => {
                tracing::warn!(error = %err, "原子认领到期定时任务失败");
                break;
            }
        }
    }
}

async fn execute_single_schedule(engine: &WorkflowEngine, sched: &ScheduleExtRow) {
    use flow_harness::{HarnessInvocation, MemoryGateSink};
    use std::collections::BTreeMap;
    use tokio::sync::mpsc;
    use uuid::Uuid;

    let storage = engine.storage();
    if flow_domain::schedule_guard::is_schedule_cutoff_due(
        sched.ends_at,
        sched.ended_at,
        Utc::now(),
    ) {
        let _ = storage
            .schedules_ext()
            .mark_schedule_ended(sched.id, "cutoff")
            .await;
        return;
    }
    if evaluate_check_script(engine, sched).await {
        let _ = storage
            .schedules_ext()
            .record_execution(
                sched.id,
                sched.project_id,
                None,
                &sched.task_mode,
                "skipped",
                "前置 check_script 返回 {\"wakeAgent\": false}，跳过本轮模型调用",
                "",
                "none",
            )
            .await;
        return;
    }
    if sched.task_mode == "ai_prompt" {
        let executor_id = sched
            .assistant_executor
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("mock");
        let Ok(harness) = engine.config().harnesses.get(executor_id) else {
            let msg = format!("执行器 `{executor_id}` 未就绪");
            let _ = storage
                .schedules_ext()
                .record_execution(
                    sched.id,
                    sched.project_id,
                    None,
                    "ai_prompt",
                    "failed",
                    &msg,
                    "",
                    "none",
                )
                .await;
            record_schedule_failure(engine, sched, &msg).await;
            return;
        };
        let scratch =
            std::env::temp_dir().join(format!("zf_sched_{}_{}", sched.id, Uuid::new_v4().simple()));
        let _ = tokio::fs::create_dir_all(&scratch).await;
        let cancel = tokio_util::sync::CancellationToken::new();
        let (tx, _rx) = mpsc::channel(32);
        let inv = HarnessInvocation {
            run_id: sched.id,
            node_id: "ai_schedule".to_string(),
            role: None,
            prompt: sched.prompt_template.clone(),
            model: sched.assistant_model.clone(),
            effort: None,
            resume_session_id: None,
            extra_args: vec![],
            readonly: true,
            workspace_dir: scratch.clone(),
            scratch_dir: scratch.clone(),
            skills: vec![],
            rules: vec![],
            allowed_tools: vec![],
            denied_tools: vec![],
            enabled_plugins: vec![],
            disabled_plugins: vec![],
            mcp_servers: vec![],
            toolhub_tools: vec![],
            toolhub_catalog: vec![],
            allow_dynamic_tool_request: false,
            allow_dynamic_subflow: false,
            allowed_subflows: vec![],
            artifact_root_dir: None,
            docker_container: None,
            env: BTreeMap::new(),
            workflow_vars: BTreeMap::new(),
            event_tx: tx,
            gate_sink: std::sync::Arc::new(MemoryGateSink::new()),
            capability_sink: None,
            subflow_sink: None,
            cancel: cancel.clone(),
        };
        let timeout = Duration::from_secs(sched.timeout_minutes.clamp(1, 1440) as u64 * 60);
        let exec_res = match tokio::time::timeout(timeout, harness.execute(inv)).await {
            Ok(res) => res,
            Err(_) => {
                cancel.cancel();
                Err(flow_harness::HarnessError::Execution(format!(
                    "AI 定时任务执行超时（{} 分钟）",
                    sched.timeout_minutes.clamp(1, 1440)
                )))
            }
        };
        let _ = tokio::fs::remove_dir_all(&scratch).await;
        match exec_res {
            Ok(out) => {
                let summary: String = out.final_output.chars().take(160).collect();
                let _ = storage
                    .schedules_ext()
                    .record_execution(
                        sched.id,
                        sched.project_id,
                        None,
                        "ai_prompt",
                        "succeeded",
                        &summary,
                        &out.final_output,
                        "none",
                    )
                    .await;
                record_schedule_success(engine, sched.id).await;
            }
            Err(err) => {
                let err_msg = err.to_string();
                let _ = storage
                    .schedules_ext()
                    .record_execution(
                        sched.id,
                        sched.project_id,
                        None,
                        "ai_prompt",
                        "failed",
                        &err_msg,
                        "",
                        "none",
                    )
                    .await;
                record_schedule_failure(engine, sched, &err_msg).await;
            }
        }
        return;
    }

    if let Ok(Some(wf)) = storage.workflows().get_by_id(sched.workflow_id).await
        && let Ok(run) = flow_storage::run_launch::launch_run(
            storage,
            flow_storage::run_launch::LaunchRequest {
                workflow: wf,
                inputs: sched.default_inputs.clone(),
                variables: serde_json::json!({ "_unattended": true, "_schedule_id": sched.id }),
                parent_run_id: None,
                triggered_by: None,
                preflight_user: None,
                available_harnesses: None,
                repository_id: None,
                base_branch: None,
                work_branch: None,
                issue_id: None,
                sandbox_overrides: None,
            },
        )
        .await
    {
        let _ = storage
            .schedules_ext()
            .record_execution(
                sched.id,
                sched.project_id,
                Some(run.id),
                "workflow",
                "running",
                "已派发定时工作流 Run",
                "",
                "none",
            )
            .await;
    }
}
