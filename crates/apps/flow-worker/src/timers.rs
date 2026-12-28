#![deny(warnings)]
//! 持久化执行定时器到期扫描器（消费 `execution_timers` 表，零外部调度 DB）。

use flow_engine::WorkflowEngine;
use flow_protocol::{FlowEvent, FlowEventCategory, RunStatus};
use flow_storage::EventBus;
use serde_json::json;

/// 扫描并触发所有到期的持久化定时器（单轮最多 50 条，幂等安全）。
pub async fn run_due_timers(engine: &WorkflowEngine) {
    let storage = engine.storage();
    let due = match storage.concurrency_timers().list_due_timers(50).await {
        Ok(items) => items,
        Err(err) => {
            tracing::warn!(error = %err, "扫描到期执行定时器失败");
            return;
        }
    };
    for timer in due {
        let run_opt = match storage.runs().get_by_id(timer.run_id).await {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!(timer_id = %timer.id, run_id = %timer.run_id, error = %err, "读取定时器关联 Run 失败");
                continue;
            }
        };
        let Some(run) = run_opt else {
            let _ = storage
                .concurrency_timers()
                .mark_timer_status(timer.id, "skipped")
                .await;
            continue;
        };
        let is_terminal = matches!(
            run.status.as_str(),
            "succeeded" | "failed" | "cancelled" | "timed_out"
        );
        if is_terminal {
            let _ = storage
                .concurrency_timers()
                .mark_timer_status(timer.id, "skipped")
                .await;
            continue;
        }

        // 先抢占状态再执行副作用，避免多 Worker 并发扫描重复触发同一计时器。
        match storage
            .concurrency_timers()
            .mark_timer_status(timer.id, "fired")
            .await
        {
            Ok(true) => {}
            Ok(false) => continue,
            Err(err) => {
                tracing::warn!(timer_id = %timer.id, error = %err, "标记定时器 fired 失败");
                continue;
            }
        }

        match timer.timer_kind.as_str() {
            "max_duration" => {
                let _ = storage.runs().request_cancel(run.id).await;
                let _ = storage
                    .event_bus()
                    .publish(&FlowEvent::new(
                        run.id,
                        timer.node_id.clone(),
                        FlowEventCategory::Control,
                        "run.timer_max_duration_fired",
                        json!({
                            "timer_id": timer.id,
                            "config_ref": timer.config_ref,
                            "payload": timer.payload_json,
                        }),
                    ))
                    .await;
                tracing::warn!(run_id = %run.id, timer_id = %timer.id, "命中 max_duration 定时器，已请求取消");
            }
            "approval_timeout" => {
                let _ = storage
                    .event_bus()
                    .publish(&FlowEvent::new(
                        run.id,
                        timer.node_id.clone(),
                        FlowEventCategory::Control,
                        "run.approval_timed_out",
                        json!({
                            "timer_id": timer.id,
                            "config_ref": timer.config_ref,
                            "payload": timer.payload_json,
                        }),
                    ))
                    .await;
                if run.status == RunStatus::WaitingApproval.as_str() {
                    let _ = storage.runs().request_cancel(run.id).await;
                }
            }
            "wait_callback" => {
                let _ = storage
                    .event_bus()
                    .publish(&FlowEvent::new(
                        run.id,
                        timer.node_id.clone(),
                        FlowEventCategory::Control,
                        "run.wait_callback_timeout",
                        json!({
                            "timer_id": timer.id,
                            "config_ref": timer.config_ref,
                            "payload": timer.payload_json,
                        }),
                    ))
                    .await;
            }
            "retry_backoff" => {
                let _ = storage.event_bus().notify_run_queued().await;
                let _ = storage
                    .event_bus()
                    .publish(&FlowEvent::new(
                        run.id,
                        timer.node_id.clone(),
                        FlowEventCategory::Lifecycle,
                        "run.retry_backoff_fired",
                        json!({ "timer_id": timer.id }),
                    ))
                    .await;
            }
            other => {
                tracing::warn!(timer_id = %timer.id, kind = other, "未知定时器类型");
            }
        }
    }
}
