//! 节点生命周期阶段耗时记录器（纯诊断）与实时活动摘要提取器。

use std::collections::BTreeSet;
use std::time::Instant;

use chrono::Utc;
use flow_protocol::{FlowEvent, FlowEventCategory, NodePhaseTiming};

/// 节点阶段耗时记录器：每个阶段仅记录首次到达时间，无副作用且不驱动状态机。
#[derive(Debug, Clone)]
pub struct PhaseRecorder {
    started: Instant,
    previous: Instant,
    marked: BTreeSet<String>,
    pub timings: Vec<NodePhaseTiming>,
}

impl Default for PhaseRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl PhaseRecorder {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            previous: now,
            marked: BTreeSet::new(),
            timings: Vec::new(),
        }
    }

    /// 幂等记录一次阶段里程碑。
    pub fn mark(&mut self, phase: &str) {
        if !self.marked.insert(phase.to_string()) {
            return;
        }
        let now = Instant::now();
        self.timings.push(NodePhaseTiming {
            phase: phase.to_string(),
            recorded_at: Utc::now(),
            phase_elapsed_ms: now.duration_since(self.previous).as_millis() as u64,
            total_elapsed_ms: now.duration_since(self.started).as_millis() as u64,
        });
        self.previous = now;
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.timings).unwrap_or_else(|_| serde_json::json!([]))
    }
}

/// 从单条标准化事件提取供大节点进度卡展示的一行实时活动摘要。
pub fn extract_activity_summary(ev: &FlowEvent) -> Option<String> {
    match ev.category {
        FlowEventCategory::Tool => {
            let name = ev
                .payload
                .get("tool_name")
                .or_else(|| ev.payload.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or(&ev.event_type);
            if ev.event_type.contains("http") {
                let st = ev
                    .payload
                    .get("status")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                Some(format!("HTTP 请求完成（{st}）"))
            } else {
                Some(format!("工具调用: {name}"))
            }
        }
        FlowEventCategory::Model => {
            if ev.stream.as_deref() == Some("thinking") {
                Some("模型思考中…".to_string())
            } else {
                Some("模型生成回复中…".to_string())
            }
        }
        FlowEventCategory::Control => {
            if ev.event_type == "agent.verification_gate" {
                let gate = ev
                    .payload
                    .get("gate")
                    .and_then(|v| v.as_str())
                    .unwrap_or("gate");
                let ok = ev
                    .payload
                    .get("passed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                Some(format!(
                    "验证门禁 {gate}: {}",
                    if ok { "通过" } else { "未通过" }
                ))
            } else {
                None
            }
        }
        FlowEventCategory::Log => {
            if ev.event_type == "shell.command_finished" {
                let code = ev
                    .payload
                    .get("exit_code")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                Some(format!("Shell 命令完成（exit={code}）"))
            } else if ev.stream.as_deref() == Some("stderr") {
                ev.payload
                    .get("line")
                    .and_then(|v| v.as_str())
                    .map(|l| format!("错误输出: {}", l.chars().take(80).collect::<String>()))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// 启动带批量合并、阶段耗时记录、静默告警与节点实时活动回写的事件转发任务。
pub fn spawn_batched_event_forwarder(
    storage: flow_storage::PgStorage,
    run_id: uuid::Uuid,
    node_id: String,
    attempt: i32,
    sandbox_id: Option<uuid::Uuid>,
    container_name: Option<String>,
    rx: tokio::sync::mpsc::Receiver<FlowEvent>,
) -> tokio::task::JoinHandle<()> {
    spawn_batched_event_forwarder_with_idle(
        storage,
        run_id,
        node_id,
        attempt,
        sandbox_id,
        container_name,
        rx,
        None,
        None,
    )
}

/// 同 [`spawn_batched_event_forwarder`]，但额外支持 `idle_timeout_secs` 静默硬超时并触发 `idle_cancel`。
#[allow(clippy::too_many_arguments)]
pub fn spawn_batched_event_forwarder_with_idle(
    storage: flow_storage::PgStorage,
    run_id: uuid::Uuid,
    node_id: String,
    attempt: i32,
    sandbox_id: Option<uuid::Uuid>,
    container_name: Option<String>,
    mut rx: tokio::sync::mpsc::Receiver<FlowEvent>,
    idle_timeout_secs: Option<u64>,
    idle_cancel: Option<tokio_util::sync::CancellationToken>,
) -> tokio::task::JoinHandle<()> {
    let idle_warn_secs = std::env::var("ZHUYE_FLOW_IDLE_WARN_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(120);
    let hard_idle_secs = idle_timeout_secs.filter(|s| *s > 0);
    tokio::spawn(async move {
        let bus = storage.event_bus();
        let mut buf: Vec<FlowEvent> = Vec::with_capacity(32);
        let mut last_activity: Option<String> = None;
        let mut receipt_saved = false;
        let mut phases = PhaseRecorder::new();
        phases.mark("claimed");
        let mut last_event_at = Instant::now();
        let mut idle_warned = false;
        let mut idle_timed_out = false;
        let _ = storage
            .runs()
            .update_node_telemetry(
                run_id,
                &node_id,
                attempt,
                sandbox_id,
                container_name.as_deref(),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .await;

        let mut tick = tokio::time::interval(std::time::Duration::from_millis(50));
        loop {
            tokio::select! {
                maybe = rx.recv() => {
                    match maybe {
                        Some(mut ev) => {
                            last_event_at = Instant::now();
                            idle_warned = false;
                            if ev.attempt.is_none() {
                                ev.attempt = Some(attempt);
                            }
                            match ev.category {
                                FlowEventCategory::Model => phases.mark("first_output_received"),
                                FlowEventCategory::Tool => phases.mark("first_tool_use"),
                                FlowEventCategory::Control if ev.event_type == "agent.verification_gate" => {
                                    phases.mark("verification_gate");
                                }
                                _ => {}
                            }
                            if ev.event_type == "agent.context_receipt" && !receipt_saved {
                                receipt_saved = true;
                                let _ = storage
                                    .runs()
                                    .update_node_telemetry(
                                        run_id, &node_id, attempt, None, None, None,
                                        None, None, None, Some(&ev.payload), None,
                                    )
                                    .await;
                            }
                            if let Some(act) = extract_activity_summary(&ev) {
                                last_activity = Some(act);
                            }
                            buf.push(ev);
                            if buf.len() >= 24 {
                                let _ = bus.publish_batch(&buf).await;
                                buf.clear();
                                if let Some(act) = last_activity.take() {
                                    let _ = storage
                                        .runs()
                                        .update_node_telemetry(
                                            run_id, &node_id, attempt, None, None, None,
                                            Some(&act), None, None, None, None,
                                        )
                                        .await;
                                }
                            }
                        }
                        None => {
                            phases.mark("finished");
                            if !buf.is_empty() {
                                let _ = bus.publish_batch(&buf).await;
                                buf.clear();
                            }
                            let pt_json = phases.to_json();
                            let act_ref = last_activity.as_deref();
                            let _ = storage
                                .runs()
                                .update_node_telemetry(
                                    run_id, &node_id, attempt, None, None, None,
                                    act_ref, None, Some(&pt_json), None, None,
                                )
                                .await;
                            break;
                        }
                    }
                }
                _ = tick.tick() => {
                    if !buf.is_empty() {
                        let _ = bus.publish_batch(&buf).await;
                        buf.clear();
                    }
                    if let Some(act) = last_activity.take() {
                        let _ = storage
                            .runs()
                            .update_node_telemetry(
                                run_id, &node_id, attempt, None, None, None,
                                Some(&act), None, None, None, None,
                            )
                            .await;
                    }
                    let idle_elapsed = last_event_at.elapsed().as_secs();
                    if idle_warn_secs > 0 && !idle_warned && idle_elapsed >= idle_warn_secs {
                        idle_warned = true;
                        let warn_ev = FlowEvent::new(
                            run_id,
                            Some(node_id.clone()),
                            FlowEventCategory::Control,
                            "node.idle_warning",
                            serde_json::json!({
                                "idle_secs": idle_elapsed,
                                "attempt": attempt,
                            }),
                        );
                        let _ = bus.publish_batch(&[warn_ev]).await;
                    }
                    if let Some(limit) = hard_idle_secs
                        && !idle_timed_out
                        && idle_elapsed >= limit
                    {
                        idle_timed_out = true;
                        let timeout_ev = FlowEvent::new(
                            run_id,
                            Some(node_id.clone()),
                            FlowEventCategory::Control,
                            "node.idle_timeout",
                            serde_json::json!({
                                "idle_secs": idle_elapsed,
                                "idle_timeout_secs": limit,
                                "attempt": attempt,
                            }),
                        );
                        let _ = bus.publish_batch(&[timeout_ev]).await;
                        if let Some(tok) = &idle_cancel {
                            tok.cancel();
                        }
                    }
                }
            }
        }
    })
}

/// 认领当前节点的待消费运行中引导（Steering）并追加至 Agent 提示词。
pub async fn drain_pending_steers_into_prompt(
    storage: &flow_storage::PgStorage,
    run_id: uuid::Uuid,
    node_id: &str,
    augmented: &mut String,
) {
    if let Ok(steers) = storage
        .node_steers()
        .claim_queued_for_node(run_id, node_id)
        .await
        && !steers.is_empty()
    {
        let lines: Vec<String> = steers
            .into_iter()
            .map(|s| format!("- {}", s.content.trim()))
            .collect();
        augmented.push_str(&format!("\n\n# 运行中补充引导指令\n{}", lines.join("\n")));
    }
}

/// 分类并持久化节点失败原因码。
pub async fn record_node_failure_reason(
    storage: &flow_storage::PgStorage,
    run_id: uuid::Uuid,
    node_id: &str,
    attempt: i32,
    err_msg: &str,
) {
    let reason = flow_protocol::FailureReason::classify_message(err_msg);
    let _ = storage
        .runs()
        .update_node_telemetry(
            run_id,
            node_id,
            attempt,
            None,
            None,
            Some(reason.as_str()),
            None,
            None,
            None,
            None,
            None,
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_recorder_marks_each_phase_once() {
        let mut rec = PhaseRecorder::new();
        rec.mark("claimed");
        rec.mark("container_ready");
        rec.mark("claimed");
        assert_eq!(rec.timings.len(), 2);
        assert_eq!(rec.timings[0].phase, "claimed");
        assert_eq!(rec.timings[1].phase, "container_ready");
    }
}
