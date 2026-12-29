#![deny(warnings)]
//! Worker 后置闭环处理：Run 自动质量评估、企微/飞书/钉钉通知推送与 AI 定时任务执行。

use std::collections::BTreeMap;

use chrono::Utc;
use flow_domain::{
    NotifyTemplateVars, RunEvalInput, build_channel_payload, compute_run_evaluation,
    hmac_sha256_hex, render_notification_text,
};
use flow_engine::{EngineOutcome, WorkflowEngine};
use flow_harness::{HarnessInvocation, MemoryGateSink};
use flow_protocol::{CredentialScope, NodeRunStatus, RunStatus};
use flow_storage::{RunRow, ScheduleExtRow};
use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

/// 在 Run 完成/挂起/失败后自动执行造工具联动唤醒、生成六维度评估报告并推送绑定的通知机器人。
pub async fn handle_post_run(engine: &WorkflowEngine, run: &RunRow, outcome: &EngineOutcome) {
    flow_engine::capability_forge::reconcile_completed_forge_run(engine, run, outcome).await;
    flow_engine::subflow_dispatch::reconcile_completed_subflow_run(engine, run, outcome).await;
    if outcome.status == RunStatus::WaitingCapability {
        flow_engine::toolhub_publish::reconcile_hot_reuse_wakeup(engine, run).await;
    }

    if matches!(
        outcome.status,
        RunStatus::Succeeded | RunStatus::Failed | RunStatus::Cancelled
    ) && let Err(err) = compute_and_save_run_eval(engine, run.id, run.project_id, outcome).await
    {
        tracing::warn!(run_id = %run.id, error = %err, "计算 Run 自动评估报告失败");
    }

    let event_type = match outcome.status {
        RunStatus::Succeeded => "run.succeeded",
        RunStatus::Failed => "run.failed",
        RunStatus::WaitingInput => "run.waiting_input",
        RunStatus::WaitingApproval => "run.waiting_approval",
        RunStatus::WaitingCapability => "run.waiting_capability",
        RunStatus::WaitingSubflow => "run.waiting_subflow",
        _ => return,
    };
    dispatch_run_notifications(engine, run, outcome, event_type).await;
}

/// 根据数据库中的 NodeRun / 产物 / 审批 / 预览记录执行确定性 Run 评估并落库。
pub async fn compute_and_save_run_eval(
    engine: &WorkflowEngine,
    run_id: Uuid,
    project_id: Option<Uuid>,
    outcome: &EngineOutcome,
) -> Result<(), String> {
    let storage = engine.storage();
    let run_opt = storage
        .runs()
        .get_by_id(run_id)
        .await
        .map_err(|e| e.to_string())?;
    let Some(fresh_run) = run_opt else {
        return Ok(());
    };
    let node_runs = storage
        .runs()
        .list_node_runs(run_id)
        .await
        .map_err(|e| e.to_string())?;
    let artifacts = storage
        .artifacts()
        .list_for_run(run_id, false)
        .await
        .map_err(|e| e.to_string())?;
    let approvals = storage
        .approvals()
        .list_by_run(run_id)
        .await
        .map_err(|e| e.to_string())?;
    let mrs = storage
        .previews_mrs()
        .list_mr_deliveries(project_id, None)
        .await
        .unwrap_or_default();
    let preview = storage
        .previews_mrs()
        .get_preview_by_run(run_id)
        .await
        .ok()
        .flatten();

    let duration_ms = match (fresh_run.started_at, fresh_run.finished_at) {
        (Some(s), Some(e)) => (e - s).num_milliseconds().max(0),
        _ => 0,
    };
    let failed_nodes = node_runs
        .iter()
        .filter(|n| n.status == NodeRunStatus::Failed.as_str())
        .count() as i64;
    let rework_count = node_runs
        .iter()
        .filter(|n| n.status == NodeRunStatus::Reworked.as_str())
        .count() as i64;
    let retry_attempts = node_runs
        .iter()
        .map(|n| (n.attempt - 1).max(0) as i64)
        .sum();
    let approval_rejections = approvals.iter().filter(|a| a.status == "rejected").count() as i64;
    let total_tokens = (outcome.usage.input_tokens + outcome.usage.output_tokens) as i64;
    let has_mr_delivery = mrs.iter().any(|m| m.run_id == Some(run_id));
    let has_preview = preview.is_some();

    let eval = compute_run_evaluation(&RunEvalInput {
        status: outcome.status.as_str().to_string(),
        duration_ms,
        total_nodes: node_runs.len() as i64,
        failed_nodes,
        retry_attempts,
        rework_count,
        total_tokens,
        cost_usd: outcome.usage.cost_usd,
        artifact_count: artifacts.len() as i64,
        approval_rejections,
        has_mr_delivery,
        has_preview,
    });

    storage
        .eval_evolution()
        .upsert_evaluation(
            run_id,
            project_id,
            eval.overall_score,
            &eval.grade,
            json!(eval.dimensions),
            eval.deterministic_facts,
            &eval.summary,
            json!(eval.recommendations),
            "deterministic_worker",
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn dispatch_run_notifications(
    engine: &WorkflowEngine,
    run: &RunRow,
    outcome: &EngineOutcome,
    event_type: &str,
) {
    let Some(vault) = &engine.config().vault else {
        return;
    };
    let Ok(bots) = engine
        .storage()
        .notifications()
        .list_bots(run.project_id)
        .await
    else {
        return;
    };
    let allow_private = flow_domain::allow_private_http_from_env();

    for bot in bots {
        if !bot.enabled {
            continue;
        }
        let subscribed = bot
            .event_types
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(event_type)));
        if !subscribed {
            continue;
        }
        if matches!(event_type, "run.succeeded" | "run.failed") {
            let dedupe_key = format!("{}:{}:{event_type}", run.id, bot.id);
            match engine
                .storage()
                .notifications()
                .try_claim_dispatch_dedupe(&dedupe_key, run.id, bot.id, event_type)
                .await
            {
                Ok(true) => {}
                Ok(false) => continue,
                Err(err) => {
                    tracing::warn!(run_id = %run.id, bot_id = %bot.id, error = %err, "通知去重登记失败");
                }
            }
        }
        let Ok(url) = vault.decrypt_hex(
            bot.id,
            CredentialScope::ProjectShared,
            bot.key_version,
            &bot.webhook_url_sealed,
        ) else {
            continue;
        };
        let vars = NotifyTemplateVars {
            event: event_type.to_string(),
            project: run
                .project_id
                .map_or_else(|| "platform".to_string(), |p| p.to_string()),
            workflow: run.workflow_id.to_string(),
            run_id: run.id.to_string(),
            status: outcome.status.as_str().to_string(),
            summary: outcome
                .error
                .clone()
                .unwrap_or_else(|| format!("节点总消耗成本 ${:.4}", outcome.usage.cost_usd)),
            url: String::new(),
        };
        let body_text = render_notification_text(&bot.message_template, &vars);
        let payload = build_channel_payload(
            &bot.channel,
            &format!("ZhuYe-Flow {event_type}"),
            &body_text,
            json!({ "run_id": run.id, "status": outcome.status.as_str() }),
        );
        let bytes = serde_json::to_vec(&payload).unwrap_or_default();

        // 强制执行 SSRF + DNS Pinning + 禁重定向，避免恶意 Webhook 地址访问内网或云元数据。
        let url_check = url.clone();
        let pinned = match tokio::task::spawn_blocking(move || {
            flow_domain::validate_outbound_url(&url_check, allow_private)
        })
        .await
        {
            Ok(Ok(addrs)) => addrs,
            Ok(Err(reason)) => {
                let _ = engine
                    .storage()
                    .notifications()
                    .record_delivery(
                        bot.id,
                        run.project_id,
                        Some(run.id),
                        event_type,
                        "failed",
                        payload,
                        None,
                        &format!("SSRF 安全拦截: {reason}"),
                    )
                    .await;
                continue;
            }
            Err(_) => continue,
        };
        let mut cb = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none());
        if !pinned.is_empty()
            && let Ok((_scheme, host, _port)) = flow_domain::parse_http_url_authority(&url)
        {
            cb = cb.resolve_to_addrs(&host, &pinned);
        }
        let Ok(http) = cb.build() else {
            continue;
        };

        let mut req = http
            .post(&url)
            .header("Content-Type", "application/json")
            .body(bytes.clone());
        if let Some(sec_sealed) = &bot.secret_sealed
            && let Ok(sec) = vault.decrypt_hex(
                bot.id,
                CredentialScope::ProjectShared,
                bot.key_version,
                sec_sealed,
            )
        {
            let sig = hmac_sha256_hex(sec.as_bytes(), &bytes);
            req = req.header("X-ZhuYe-Signature", format!("sha256={sig}"));
        }
        match req.send().await {
            Ok(mut resp) => {
                let code = resp.status().as_u16() as i32;
                let status = if resp.status().is_success() {
                    "sent"
                } else {
                    "failed"
                };
                let mut buf = Vec::with_capacity(4096);
                while let Ok(Some(chunk)) = resp.chunk().await {
                    let remain = (64 * 1024usize).saturating_sub(buf.len());
                    if chunk.len() > remain {
                        buf.extend_from_slice(&chunk[..remain]);
                        break;
                    }
                    buf.extend_from_slice(&chunk);
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let _ = engine
                    .storage()
                    .notifications()
                    .record_delivery(
                        bot.id,
                        run.project_id,
                        Some(run.id),
                        event_type,
                        status,
                        payload,
                        Some(code),
                        &text,
                    )
                    .await;
            }
            Err(err) => {
                let _ = engine
                    .storage()
                    .notifications()
                    .record_delivery(
                        bot.id,
                        run.project_id,
                        Some(run.id),
                        event_type,
                        "failed",
                        payload,
                        None,
                        &err.to_string(),
                    )
                    .await;
            }
        }
    }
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
    let storage = engine.storage();
    if sched.task_mode == "ai_prompt" {
        let executor_id = sched
            .assistant_executor
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("mock");
        let Ok(harness) = engine.config().harnesses.get(executor_id) else {
            let _ = storage
                .schedules_ext()
                .record_execution(
                    sched.id,
                    sched.project_id,
                    None,
                    "ai_prompt",
                    "failed",
                    "执行器未就绪",
                    "",
                    "none",
                )
                .await;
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
        let timeout =
            std::time::Duration::from_secs(sched.timeout_minutes.clamp(1, 1440) as u64 * 60);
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
            }
            Err(err) => {
                let _ = storage
                    .schedules_ext()
                    .record_execution(
                        sched.id,
                        sched.project_id,
                        None,
                        "ai_prompt",
                        "failed",
                        &err.to_string(),
                        "",
                        "none",
                    )
                    .await;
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
                variables: serde_json::json!({ "_unattended": true }),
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
