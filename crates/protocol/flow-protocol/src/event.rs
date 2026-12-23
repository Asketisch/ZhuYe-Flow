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
    let event_type = payload
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("zhuye.unknown")
        .to_string();

    let (category, stream) = match &ev.msg {
        zhuye_protocol::EventMsg::ToolCallBegin(_)
        | zhuye_protocol::EventMsg::ToolCallEnd(_)
        | zhuye_protocol::EventMsg::ToolCallArgsDelta(_)
        | zhuye_protocol::EventMsg::ToolCallOutputDelta(_)
        | zhuye_protocol::EventMsg::ToolExecutionRequest(_)
        | zhuye_protocol::EventMsg::McpToolInvoked(_) => (FlowEventCategory::Tool, None),
        zhuye_protocol::EventMsg::TokenCount(_)
        | zhuye_protocol::EventMsg::ContextComposition(_) => (FlowEventCategory::Usage, None),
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
        | zhuye_protocol::EventMsg::McpElicitation(_) => (FlowEventCategory::Control, None),
        zhuye_protocol::EventMsg::Error(_)
        | zhuye_protocol::EventMsg::StreamError(_)
        | zhuye_protocol::EventMsg::McpServerFailed(_)
        | zhuye_protocol::EventMsg::LspServerFailed(_) => {
            (FlowEventCategory::Log, Some("stderr".to_string()))
        }
        zhuye_protocol::EventMsg::SubagentProgress(_)
        | zhuye_protocol::EventMsg::ContextCompacted(_)
        | zhuye_protocol::EventMsg::Routing(_)
        | zhuye_protocol::EventMsg::McpServerStarted(_)
        | zhuye_protocol::EventMsg::LspServerStarted(_)
        | zhuye_protocol::EventMsg::ConfigReloaded(_) => {
            (FlowEventCategory::Log, Some("system".to_string()))
        }
        _ => (FlowEventCategory::Lifecycle, None),
    };

    let span_id = payload
        .get("call_id")
        .or_else(|| payload.get("request_id"))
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
