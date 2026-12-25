#![deny(warnings)]
//! 运行事件到 Agent 结构化执行轨迹条目的映射辅助（兼容原生与 Claude/Codex/Gemini/ACP 外部 CLI）。

use flow_protocol::{AgentTraceItem, AgentTraceKind};
use flow_storage::RunEventRow;

/// 提取原生或外部 CLI（Claude/Codex/Gemini/ACP）模型事件中的可读文本正文。
pub(crate) fn extract_stream_text(payload: &serde_json::Value) -> Option<String> {
    for key in ["delta", "text", "result", "content"] {
        if let Some(s) = payload.get(key).and_then(|v| v.as_str())
            && !s.is_empty()
        {
            return Some(s.to_string());
        }
    }
    for ptr in [
        "/delta/text",
        "/item/text",
        "/message/text",
        "/response/text",
    ] {
        if let Some(s) = payload.pointer(ptr).and_then(|v| v.as_str())
            && !s.is_empty()
        {
            return Some(s.to_string());
        }
    }
    for arr_ptr in ["/message/content", "/content", "/item/content"] {
        if let Some(arr) = payload.pointer(arr_ptr).and_then(|v| v.as_array()) {
            let parts: Vec<&str> = arr
                .iter()
                .filter_map(|item| {
                    item.get("text")
                        .or_else(|| item.get("thinking"))
                        .and_then(|v| v.as_str())
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return Some(parts.join("\n"));
            }
        }
    }
    None
}

/// 将单条持久化 `RunEventRow` 映射为前端 Agent 轨迹时间线条目。
pub(crate) fn event_to_trace_item(ev: &RunEventRow) -> AgentTraceItem {
    let (kind, title, detail) = match ev.category.as_str() {
        "model" if ev.stream.as_deref() == Some("thinking") => (
            AgentTraceKind::Thinking,
            "模型推理".to_string(),
            extract_stream_text(&ev.payload),
        ),
        "model" => (
            AgentTraceKind::Message,
            "Agent 输出".to_string(),
            extract_stream_text(&ev.payload),
        ),
        "tool" if ev.event_type.contains("result") || ev.event_type.contains("end") => (
            AgentTraceKind::ToolResult,
            format!("工具结果 · {}", ev.event_type),
            ev.payload
                .get("output")
                .or_else(|| ev.payload.get("body_preview"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "tool" => (
            AgentTraceKind::ToolCall,
            ev.payload
                .get("tool_name")
                .or_else(|| ev.payload.get("name"))
                .and_then(|v| v.as_str())
                .map_or_else(
                    || format!("工具调用 · {}", ev.event_type),
                    |n| format!("工具调用 · {n}"),
                ),
            ev.payload
                .get("command")
                .or_else(|| ev.payload.get("url"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "control" if ev.event_type == "agent.verification_gate" => (
            AgentTraceKind::Gate,
            format!(
                "验证门禁 · {}",
                ev.payload
                    .get("gate")
                    .and_then(|v| v.as_str())
                    .unwrap_or("gate")
            ),
            ev.payload
                .get("stdout")
                .or_else(|| ev.payload.get("stderr"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "control" if ev.event_type == "node.steered" => (
            AgentTraceKind::Steer,
            "运行中引导".to_string(),
            ev.payload
                .get("content")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "log" if ev.event_type == "shell.command_finished" => (
            AgentTraceKind::Command,
            ev.payload
                .get("command")
                .and_then(|v| v.as_str())
                .map_or_else(|| "Shell 命令".to_string(), |c| format!("$ {c}")),
            ev.payload
                .get("stdout")
                .or_else(|| ev.payload.get("stderr"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "log" if ev.stream.as_deref() == Some("stderr") => (
            AgentTraceKind::Error,
            ev.event_type.clone(),
            ev.payload
                .get("line")
                .or_else(|| ev.payload.get("message"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "lifecycle" => (AgentTraceKind::Phase, ev.event_type.clone(), None),
        _ => (
            AgentTraceKind::Log,
            ev.event_type.clone(),
            ev.payload
                .get("line")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
    };
    AgentTraceItem {
        seq: ev.seq,
        attempt: ev.attempt,
        kind,
        event_type: ev.event_type.clone(),
        title,
        detail,
        stream: ev.stream.clone(),
        truncated: ev.truncated,
        full_output_uri: ev.full_output_uri.clone(),
        payload: ev.payload.clone(),
        created_at: ev.created_at,
    }
}
