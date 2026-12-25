//! 外部 Agent CLI 流式输出（`stream-json` / Codex JSONL / 通用 JSONL / 纯文本）状态机解析器。
//!
//! 解决早期逐行拼接导致的三类核心缺陷：
//! 1. **输出重复拼接**：区分流式增量（delta 无换行直拼）、完整助手消息与权威终态 `result`，终态替代而非叠拼；
//! 2. **Token 与成本翻倍**：分离单步 `usage` 与终态累计 `result.usage`/`turn.completed`，避免重复计费；
//! 3. **会话标识丢失**：提取 `session_id` / `thread_id` / `conversation_id` 供 `self_loop` 续跑。

use flow_protocol::{FlowEvent, FlowEventCategory, TokenUsage};
use serde_json::{Value, json};
use uuid::Uuid;

/// 外部 CLI 输出流解析器类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamParserKind {
    ClaudeStreamJson,
    CodexJsonl,
    GenericJsonl,
    PlainText,
}

impl StreamParserKind {
    /// 由配置字符串解析流解析器类型。
    pub fn from_name(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude_stream_json" | "claude" => Self::ClaudeStreamJson,
            "codex_jsonl" | "codex" => Self::CodexJsonl,
            "plain_text" | "text" => Self::PlainText,
            _ => Self::GenericJsonl,
        }
    }
}

/// 流式解析器最终归并结果。
#[derive(Debug, Clone, Default)]
pub struct ParsedStreamResult {
    pub final_output: String,
    pub usage: TokenUsage,
    pub session_id: Option<String>,
    pub tool_call_count: u64,
    pub turn_count: u64,
}

/// 外部 CLI 单次调用的事件流状态累积器。
pub struct ExternalStreamAccumulator {
    provider_id: String,
    parser: StreamParserKind,
    delta_buf: String,
    last_assistant_msg: String,
    final_result: Option<String>,
    step_usage: TokenUsage,
    cumulative_usage: TokenUsage,
    session_id: Option<String>,
    tool_call_count: u64,
    turn_count: u64,
}

impl ExternalStreamAccumulator {
    /// 构造指定提供方与解析器类型的状态累积器。
    pub fn new(provider_id: impl Into<String>, parser: StreamParserKind) -> Self {
        Self {
            provider_id: provider_id.into(),
            parser,
            delta_buf: String::new(),
            last_assistant_msg: String::new(),
            final_result: None,
            step_usage: TokenUsage::default(),
            cumulative_usage: TokenUsage::default(),
            session_id: None,
            tool_call_count: 0,
            turn_count: 0,
        }
    }

    /// 消费外部 CLI 的一行 stdout 输出，更新内部状态并返回标准化 [`FlowEvent`]。
    pub fn feed_line(&mut self, run_id: Uuid, node_id: &str, line: &str) -> FlowEvent {
        if self.parser == StreamParserKind::PlainText {
            return self.push_plain_line(run_id, node_id, line);
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            return self.push_plain_line(run_id, node_id, line);
        };
        if !val.is_object() {
            return self.push_plain_line(run_id, node_id, line);
        }

        // 提取会话/线程 ID（Claude: session_id，Codex: thread_id，部分 CLI: conversation_id）
        if let Some(sid) = val
            .get("session_id")
            .or_else(|| val.get("thread_id"))
            .or_else(|| val.get("conversation_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.session_id = Some(sid.to_string());
        }

        let typ = val.get("type").and_then(Value::as_str).unwrap_or("message");

        let (category, stream) = classify_event(typ, &val);
        self.update_counts_and_text(typ, &val, category);
        self.update_usage(typ, &val);

        let mut ev = FlowEvent::new(
            run_id,
            Some(node_id.to_string()),
            category,
            format!("external.{}.{typ}", self.provider_id),
            val.clone(),
        );
        ev.stream = stream;
        ev.span_id = val
            .get("call_id")
            .or_else(|| val.get("id"))
            .or_else(|| val.pointer("/item/id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        ev
    }

    fn push_plain_line(&mut self, run_id: Uuid, node_id: &str, line: &str) -> FlowEvent {
        if !self.delta_buf.is_empty() {
            self.delta_buf.push('\n');
        }
        self.delta_buf.push_str(line);
        let mut ev = FlowEvent::new(
            run_id,
            Some(node_id.to_string()),
            FlowEventCategory::Log,
            format!("external.{}.stdout", self.provider_id),
            json!({ "line": line }),
        );
        ev.stream = Some("stdout".to_string());
        ev
    }

    fn update_counts_and_text(&mut self, typ: &str, val: &Value, category: FlowEventCategory) {
        if matches!(typ, "turn.started" | "turn_started") {
            self.turn_count += 1;
        }
        if category == FlowEventCategory::Tool && !typ.contains("delta") && typ != "tool_result" {
            self.tool_call_count += 1;
        }
        // Claude stream-json 常在 assistant.message.content[] 内携带 tool_use 块
        if typ == "assistant"
            && let Some(blocks) = val.pointer("/message/content").and_then(Value::as_array)
        {
            let nested_tools = blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                .count() as u64;
            self.tool_call_count += nested_tools;
            self.turn_count += 1;
        }

        // 1. 权威终态结果（优先替换而非拼接到增量缓冲）
        if matches!(typ, "result" | "response.completed") {
            if let Some(res) = val
                .get("result")
                .or_else(|| val.get("text"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                self.final_result = Some(res.to_string());
            }
            return;
        }

        // 2. 流式增量分片（直拼，禁止插入伪造换行符）
        if matches!(
            typ,
            "content_block_delta" | "text_delta" | "message_delta" | "agent_message_delta"
        ) || val.pointer("/delta/text").is_some()
        {
            if let Some(delta) = val
                .pointer("/delta/text")
                .or_else(|| val.get("delta").and_then(|d| d.as_str().map(|_| d)))
                .and_then(Value::as_str)
            {
                self.delta_buf.push_str(delta);
            }
            return;
        }

        // 3. 完整助手消息（Codex item.completed / Claude assistant / 通用 message）
        if typ == "item.completed" {
            let item_type = val
                .pointer("/item/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            if matches!(item_type, "agent_message" | "assistant_message" | "message")
                && let Some(t) = val
                    .pointer("/item/text")
                    .or_else(|| val.pointer("/item/content"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            {
                self.last_assistant_msg = t.to_string();
            }
            return;
        }

        if matches!(typ, "assistant" | "message" | "text" | "agent_message") {
            let msg_text = val
                .get("text")
                .or_else(|| val.get("message"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| extract_content_blocks(val.pointer("/message/content")))
                .or_else(|| extract_content_blocks(val.get("content")));
            if let Some(t) = msg_text.filter(|s| !s.is_empty()) {
                self.last_assistant_msg = t;
            }
        }
    }

    fn update_usage(&mut self, typ: &str, val: &Value) {
        let usage_obj = val
            .get("usage")
            .or_else(|| val.pointer("/message/usage"))
            .or_else(|| val.pointer("/stats/usage"));
        let top_cost = val.get("total_cost_usd").and_then(Value::as_f64);
        if usage_obj.is_none() && top_cost.is_none() {
            return;
        }
        let u = extract_usage_from_json(usage_obj, top_cost);
        let is_cumulative = matches!(
            typ,
            "result" | "turn.completed" | "response.completed" | "session.completed"
        ) || top_cost.is_some();
        if is_cumulative {
            // 终态统计代表全回合累计值：直接覆盖为权威汇总，避免与单步 usage 重复累加。
            self.cumulative_usage = u;
        } else {
            self.step_usage.add_assign(&u);
        }
    }

    /// 结束事件流并输出最终去重文本、准确用量与捕获的 `session_id`。
    pub fn finish(self) -> ParsedStreamResult {
        let final_output = self
            .final_result
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.last_assistant_msg.is_empty()).then_some(self.last_assistant_msg))
            .unwrap_or(self.delta_buf);
        let has_cum = self.cumulative_usage.input_tokens + self.cumulative_usage.output_tokens > 0
            || self.cumulative_usage.cost_usd > 0.0;
        let usage = if has_cum {
            self.cumulative_usage
        } else {
            self.step_usage
        };
        ParsedStreamResult {
            final_output,
            usage,
            session_id: self.session_id,
            tool_call_count: self.tool_call_count,
            turn_count: self.turn_count.max(1),
        }
    }
}

fn classify_event(typ: &str, val: &Value) -> (FlowEventCategory, Option<String>) {
    match typ {
        "tool_use" | "tool_call" | "tool_result" => (FlowEventCategory::Tool, None),
        "item.started" | "item.completed" => {
            let item_type = val
                .pointer("/item/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            if matches!(item_type, "agent_message" | "assistant_message" | "message") {
                (FlowEventCategory::Model, Some("assistant".to_string()))
            } else if item_type == "reasoning" {
                (FlowEventCategory::Model, Some("thinking".to_string()))
            } else {
                (FlowEventCategory::Tool, None)
            }
        }
        "usage" => (FlowEventCategory::Usage, None),
        "thinking" | "reasoning" => (FlowEventCategory::Model, Some("thinking".to_string())),
        "assistant"
        | "text"
        | "result"
        | "message"
        | "content_block_delta"
        | "text_delta"
        | "message_delta"
        | "agent_message"
        | "agent_message_delta" => (FlowEventCategory::Model, Some("assistant".to_string())),
        "system" | "init" | "thread.started" | "turn.started" | "turn.completed" => {
            (FlowEventCategory::Lifecycle, None)
        }
        "error" | "turn.failed" => (FlowEventCategory::Log, Some("stderr".to_string())),
        _ => (FlowEventCategory::Log, Some("stdout".to_string())),
    }
}

fn extract_content_blocks(node: Option<&Value>) -> Option<String> {
    let arr = node?.as_array()?;
    let joined = arr
        .iter()
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    (!joined.is_empty()).then_some(joined)
}

fn extract_usage_from_json(usage_obj: Option<&Value>, top_cost: Option<f64>) -> TokenUsage {
    let u = usage_obj.cloned().unwrap_or(Value::Null);
    let input_tokens = u
        .get("input_tokens")
        .or_else(|| u.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = u
        .get("output_tokens")
        .or_else(|| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read_tokens = u
        .get("cache_read_input_tokens")
        .or_else(|| u.get("cached_tokens"))
        .or_else(|| u.get("cached_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write_tokens = u
        .get("cache_creation_input_tokens")
        .or_else(|| u.get("cache_write_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reasoning_tokens = u
        .get("reasoning_tokens")
        .or_else(|| u.pointer("/output_tokens_details/reasoning_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cost_usd = top_cost
        .or_else(|| u.get("cost_usd").and_then(Value::as_f64))
        .unwrap_or(0.0);
    TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        reasoning_tokens,
        cost_usd,
        provider: String::new(),
        model: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_stream_json_deduplicates_output_usage_and_captures_session() {
        let mut acc =
            ExternalStreamAccumulator::new("claude-code", StreamParserKind::ClaudeStreamJson);
        let run_id = Uuid::new_v4();
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"system","subtype":"init","session_id":"sess-abc-123"}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello "}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"World"}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"},{"type":"text","text":"Hello World"}],"usage":{"input_tokens":100,"output_tokens":20}}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"result","session_id":"sess-abc-123","result":"Hello World","usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":50},"total_cost_usd":0.004}"#,
        );

        let res = acc.finish();
        // 终态 result 不应与 delta/assistant 重复拼接
        assert_eq!(res.final_output, "Hello World");
        // 终态 usage 不应与 assistant 单步 usage 叠加导致翻倍
        assert_eq!(res.usage.input_tokens, 100);
        assert_eq!(res.usage.output_tokens, 20);
        assert_eq!(res.usage.cache_read_tokens, 50);
        assert!((res.usage.cost_usd - 0.004).abs() < 1e-9);
        assert_eq!(res.session_id.as_deref(), Some("sess-abc-123"));
        assert_eq!(res.tool_call_count, 1);
    }

    #[test]
    fn codex_jsonl_extracts_thread_id_agent_message_and_turn_usage() {
        let mut acc = ExternalStreamAccumulator::new("codex", StreamParserKind::CodexJsonl);
        let run_id = Uuid::new_v4();
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"thread.started","thread_id":"th-999"}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"cargo test"}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"All tests passed."}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"turn.completed","usage":{"input_tokens":300,"cached_input_tokens":120,"output_tokens":45}}"#,
        );

        let res = acc.finish();
        assert_eq!(res.final_output, "All tests passed.");
        assert_eq!(res.session_id.as_deref(), Some("th-999"));
        assert_eq!(res.usage.input_tokens, 300);
        assert_eq!(res.usage.cache_read_tokens, 120);
        assert_eq!(res.usage.output_tokens, 45);
        assert_eq!(res.tool_call_count, 1);
    }

    #[test]
    fn delta_chunks_concatenate_without_spurious_newlines() {
        let mut acc = ExternalStreamAccumulator::new("cursor", StreamParserKind::GenericJsonl);
        let run_id = Uuid::new_v4();
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"text_delta","delta":{"text":"foo"}}"#,
        );
        acc.feed_line(
            run_id,
            "n1",
            r#"{"type":"text_delta","delta":{"text":"bar"}}"#,
        );
        let res = acc.finish();
        assert_eq!(res.final_output, "foobar");
    }
}
