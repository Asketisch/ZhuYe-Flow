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
}

/// 将 `zhuye-protocol::Event` 投影为标准 [`FlowEvent`] 的辅助函数。
pub fn from_zhuye_event(run_id: Uuid, node_id: &str, ev: &zhuye_protocol::Event) -> FlowEvent {
    let payload = serde_json::to_value(&ev.msg).unwrap_or(serde_json::Value::Null);
    let event_type = payload
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("zhuye.unknown")
        .to_string();

    let category = match &ev.msg {
        zhuye_protocol::EventMsg::ToolCallBegin(_)
        | zhuye_protocol::EventMsg::ToolCallEnd(_)
        | zhuye_protocol::EventMsg::ToolCallArgsDelta(_)
        | zhuye_protocol::EventMsg::ToolCallOutputDelta(_) => FlowEventCategory::Tool,
        zhuye_protocol::EventMsg::TokenCount(_) => FlowEventCategory::Usage,
        zhuye_protocol::EventMsg::AgentMessageDelta(_)
        | zhuye_protocol::EventMsg::AgentMessage(_)
        | zhuye_protocol::EventMsg::ThinkingDelta(_) => FlowEventCategory::Model,
        zhuye_protocol::EventMsg::ApprovalRequest(_) => FlowEventCategory::Control,
        _ => FlowEventCategory::Lifecycle,
    };

    FlowEvent {
        seq: 0,
        run_id,
        node_id: Some(node_id.to_string()),
        category,
        event_type: format!("zhuye.{event_type}"),
        payload,
        timestamp: Utc::now(),
    }
}
