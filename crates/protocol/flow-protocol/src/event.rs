//! 工作流运行时标准化事件信封。
//!
//! 将节点生命周期事件、`zhuye-protocol::EventMsg` 归一化流以及人工审批事件
//! 统一封装为可持久化与实时 SSE 推送的 [`FlowEvent`]。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 事件大类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowEventCategory {
    /// 工作流或节点生命周期状态变更。
    Lifecycle,
    /// 模型推理与文本增量。
    Model,
    /// 工具调用开始、参数与结果。
    Tool,
    /// Token 用量与成本统计。
    Usage,
    /// 人工审批与路由决定。
    Control,
    /// 标准输出/错误或脱敏诊断日志。
    Log,
}

/// 标准化工作流事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowEvent {
    /// Run 内单调递增序号（未落库前可为 0）。
    pub seq: i64,
    /// 所属 Run ID。
    pub run_id: Uuid,
    /// 关联节点 ID（Run 级事件为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// 事件分类。
    pub category: FlowEventCategory,
    /// 具体事件类型名（例如 `node.started` / `tool.begin` / `route.decided`）。
    pub event_type: String,
    /// 事件载荷（由消费端按 `event_type` 解析，或直接透传 `zhuye_protocol::EventMsg`）。
    pub payload: serde_json::Value,
    /// 事件产生时间戳。
    pub timestamp: DateTime<Utc>,
    /// 关联的节点执行轮次（`node_runs.attempt`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i32>,
    /// 结构化 Span ID（如工具调用 ID / 子代理 ID）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_id: Option<String>,
    /// 父级 Span ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_span_id: Option<String>,
    /// 输出通道标识（`stdout` / `stderr` / `thinking` / `assistant` / `system`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    /// 源记录是否因字节预算被截断。
    #[serde(default)]
    pub truncated: bool,
    /// 若被截断且已落产物库，记录完整输出 URI。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_output_uri: Option<String>,
}

impl FlowEvent {
    /// 构造带默认追踪元数据的 [`FlowEvent`]。
    pub fn new(
        run_id: Uuid,
        node_id: Option<String>,
        category: FlowEventCategory,
        event_type: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            seq: 0,
            run_id,
            node_id,
            category,
            event_type: event_type.into(),
            payload,
            timestamp: Utc::now(),
            attempt: None,
            span_id: None,
            parent_span_id: None,
            stream: None,
            truncated: false,
            full_output_uri: None,
        }
    }
}

/// 将 `zhuye-protocol::Event` 投影为标准 [`FlowEvent`] 的辅助函数。
pub fn from_zhuye_event(run_id: Uuid, node_id: &str, ev: &zhuye_protocol::Event) -> FlowEvent {
    let payload = serde_json::to_value(&ev.msg).unwrap_or(serde_json::Value::Null);
    // 优先使用协议枚举的稳定判别串，避免 serde 序列化异常时退化为 `zhuye.zhuye.unknown`
    let event_type = ev.msg.discriminant();

    let (category, stream) = match &ev.msg {
        zhuye_protocol::EventMsg::ToolCallBegin(_)
        | zhuye_protocol::EventMsg::ToolCallEnd(_)
        | zhuye_protocol::EventMsg::ToolCallArgsDelta(_)
        | zhuye_protocol::EventMsg::ToolCallOutputDelta(_)
        | zhuye_protocol::EventMsg::ToolExecutionRequest(_)
        | zhuye_protocol::EventMsg::ToolExecutionCancel(_)
        | zhuye_protocol::EventMsg::ToolExecutionUncertain(_)
        | zhuye_protocol::EventMsg::McpToolInvoked(_) => (FlowEventCategory::Tool, None),
        zhuye_protocol::EventMsg::TokenCount(_)
        | zhuye_protocol::EventMsg::ContextComposition(_)
        | zhuye_protocol::EventMsg::TaskBudgetSnapshot(_) => (FlowEventCategory::Usage, None),
        zhuye_protocol::EventMsg::ThinkingDelta(_) => {
            (FlowEventCategory::Model, Some("thinking".to_string()))
        }
        zhuye_protocol::EventMsg::AgentMessageDelta(_)
        | zhuye_protocol::EventMsg::AgentMessage(_)
        | zhuye_protocol::EventMsg::AgentMessageReset(_) => {
            (FlowEventCategory::Model, Some("assistant".to_string()))
        }
        zhuye_protocol::EventMsg::ApprovalRequest(_)
        | zhuye_protocol::EventMsg::InteractionResolved(_)
        | zhuye_protocol::EventMsg::AskUserQuestion(_)
        | zhuye_protocol::EventMsg::AskUserInput(_)
        | zhuye_protocol::EventMsg::PermissionBubble(_)
        | zhuye_protocol::EventMsg::PlanRequest(_)
        | zhuye_protocol::EventMsg::PlanReady(_)
        | zhuye_protocol::EventMsg::PlanApproved(_)
        | zhuye_protocol::EventMsg::PlanRejected(_)
        | zhuye_protocol::EventMsg::PlanDraftUpdated(_)
        | zhuye_protocol::EventMsg::PlanStep(_)
        | zhuye_protocol::EventMsg::PermissionModeChanged(_)
        | zhuye_protocol::EventMsg::McpElicitation(_)
        | zhuye_protocol::EventMsg::SteerQueued(_)
        | zhuye_protocol::EventMsg::SteerDrained(_)
        | zhuye_protocol::EventMsg::PendingInteractions(_)
        | zhuye_protocol::EventMsg::HookStarted(_)
        | zhuye_protocol::EventMsg::HookFinished(_)
        | zhuye_protocol::EventMsg::HookInvocationRequest(_) => (FlowEventCategory::Control, None),
        zhuye_protocol::EventMsg::Error(_)
        | zhuye_protocol::EventMsg::StreamError(_)
        | zhuye_protocol::EventMsg::McpServerFailed(_)
        | zhuye_protocol::EventMsg::LspServerFailed(_)
        | zhuye_protocol::EventMsg::QuotaExhausted(_) => {
            (FlowEventCategory::Log, Some("stderr".to_string()))
        }
        zhuye_protocol::EventMsg::SubagentProgress(_)
        | zhuye_protocol::EventMsg::SubagentStatus(_)
        | zhuye_protocol::EventMsg::SideChannelStarted(_)
        | zhuye_protocol::EventMsg::SideChannelFinished(_)
        | zhuye_protocol::EventMsg::SideChannelStatus(_)
        | zhuye_protocol::EventMsg::ContextCompacted(_)
        | zhuye_protocol::EventMsg::Routing(_)
        | zhuye_protocol::EventMsg::McpServerStarted(_)
        | zhuye_protocol::EventMsg::LspServerStarted(_)
        | zhuye_protocol::EventMsg::ConfigReloaded(_)
        | zhuye_protocol::EventMsg::PluginLoaded(_)
        | zhuye_protocol::EventMsg::PluginsConfigured(_)
        | zhuye_protocol::EventMsg::PluginState(_)
        | zhuye_protocol::EventMsg::PromptList(_)
        | zhuye_protocol::EventMsg::PromptSwitched(_)
        | zhuye_protocol::EventMsg::ExtensionsRescanned(_)
        | zhuye_protocol::EventMsg::GuardStats(_)
        | zhuye_protocol::EventMsg::CacheWarming(_)
        | zhuye_protocol::EventMsg::StreamRecoveryStarted(_)
        | zhuye_protocol::EventMsg::StreamRecoveryAnchorSelected(_)
        | zhuye_protocol::EventMsg::StreamRecoveryTailDiscarded(_)
        | zhuye_protocol::EventMsg::StreamRecoveryRetryStarted(_)
        | zhuye_protocol::EventMsg::BackgroundTaskUpdated(_)
        | zhuye_protocol::EventMsg::WorkspaceChanges(_)
        | zhuye_protocol::EventMsg::CollabStarted(_)
        | zhuye_protocol::EventMsg::CollabMessage(_)
        | zhuye_protocol::EventMsg::CollabFinished(_)
        | zhuye_protocol::EventMsg::Custom(_) => {
            (FlowEventCategory::Log, Some("system".to_string()))
        }
        zhuye_protocol::EventMsg::SessionConfigured(_)
        | zhuye_protocol::EventMsg::TurnStarted(_)
        | zhuye_protocol::EventMsg::TurnComplete(_)
        | zhuye_protocol::EventMsg::TurnAborted(_)
        | zhuye_protocol::EventMsg::TurnRewound(_)
        | zhuye_protocol::EventMsg::SubmissionClosed
        | zhuye_protocol::EventMsg::ShutdownComplete
        | zhuye_protocol::EventMsg::SessionTitleUpdated(_)
        | zhuye_protocol::EventMsg::SessionForked(_) => (FlowEventCategory::Lifecycle, None),
    };

    let span_id = payload
        .get("call_id")
        .or_else(|| payload.get("request_id"))
        .or_else(|| payload.get("plan_id"))
        .or_else(|| payload.get("task_id"))
        .or_else(|| payload.get("hook_id"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    FlowEvent {
        seq: 0,
        run_id,
        node_id: Some(node_id.to_string()),
        category,
        event_type: format!("zhuye.{event_type}"),
        payload,
        timestamp: Utc::now(),
        attempt: None,
        span_id,
        parent_span_id: None,
        stream,
        truncated: false,
        full_output_uri: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhuye_protocol::{
        Event, EventMsg, PlanApprovedEvent, PlanId, QuotaExhaustedEvent, SteerQueuedEvent,
        SteeringPriorityMirror, TaskBudgetSnapshotEvent, ToolExecutionCancelEvent, TurnId,
    };

    fn make_ev(msg: EventMsg) -> Event {
        Event {
            id: "sub-1".to_string(),
            seq: 1,
            msg,
        }
    }

    #[test]
    fn from_zhuye_event_uses_discriminant_and_maps_v0133_variants() {
        let run_id = Uuid::new_v4();
        let pid = PlanId::new();

        let plan_ev = from_zhuye_event(
            run_id,
            "n1",
            &make_ev(EventMsg::PlanApproved(PlanApprovedEvent { plan_id: pid })),
        );
        assert_eq!(plan_ev.event_type, "zhuye.plan_approved");
        assert_eq!(plan_ev.category, FlowEventCategory::Control);
        assert_eq!(plan_ev.span_id.as_deref(), Some(pid.0.to_string().as_str()));

        let steer_ev = from_zhuye_event(
            run_id,
            "n1",
            &make_ev(EventMsg::SteerQueued(SteerQueuedEvent {
                priority: SteeringPriorityMirror::Now,
                item_count: 1,
                queue_depth: 2,
            })),
        );
        assert_eq!(steer_ev.event_type, "zhuye.steer_queued");
        assert_eq!(steer_ev.category, FlowEventCategory::Control);

        let cancel_ev = from_zhuye_event(
            run_id,
            "n1",
            &make_ev(EventMsg::ToolExecutionCancel(ToolExecutionCancelEvent {
                call_id: "c-42".to_string(),
                reason: Some("timeout".to_string()),
            })),
        );
        assert_eq!(cancel_ev.event_type, "zhuye.tool_execution_cancel");
        assert_eq!(cancel_ev.category, FlowEventCategory::Tool);
        assert_eq!(cancel_ev.span_id.as_deref(), Some("c-42"));

        let budget_ev = from_zhuye_event(
            run_id,
            "n1",
            &make_ev(EventMsg::TaskBudgetSnapshot(TaskBudgetSnapshotEvent {
                task_id: "t-1".to_string(),
                turn_id: TurnId::new(),
                estimated_tokens: 100,
                actual_tokens: 90,
                reserved_tokens: 10,
                unknown_estimated_tokens: 0,
                unknown_calls: 0,
                estimate_overrun_tokens: 0,
                dispatched_subagents: 1,
            })),
        );
        assert_eq!(budget_ev.event_type, "zhuye.task_budget_snapshot");
        assert_eq!(budget_ev.category, FlowEventCategory::Usage);

        let quota_ev = from_zhuye_event(
            run_id,
            "n1",
            &make_ev(EventMsg::QuotaExhausted(QuotaExhaustedEvent {
                provider: "openai".to_string(),
                label: "default".to_string(),
                used_tokens: 1000,
                max_tokens: 1000,
                window_ends_secs: 60,
            })),
        );
        assert_eq!(quota_ev.event_type, "zhuye.quota_exhausted");
        assert_eq!(quota_ev.category, FlowEventCategory::Log);
        assert_eq!(quota_ev.stream.as_deref(), Some("stderr"));

        let shutdown_ev = from_zhuye_event(run_id, "n1", &make_ev(EventMsg::ShutdownComplete));
        assert_eq!(shutdown_ev.event_type, "zhuye.shutdown_complete");
        assert!(!shutdown_ev.event_type.starts_with("zhuye.zhuye."));
        assert_eq!(shutdown_ev.category, FlowEventCategory::Lifecycle);
    }
}
