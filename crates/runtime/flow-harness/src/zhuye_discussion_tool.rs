#![deny(warnings)]
//! 供运行期 Agent 主动召集多子代理工具评议团的宿主工具（`convene_tool_council`）。

use async_trait::async_trait;
use serde_json::{Value, json};
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_tools::{Tool, ToolContext};

use crate::zhuye_discussion::{DiscussionRunRequest, run_discussion_with_lead};

/// 召集多子代理工具评议团并返回结构化裁决的宿主工具。
pub struct ConveneToolCouncilTool {
    req_template: DiscussionRunRequest,
}

impl ConveneToolCouncilTool {
    pub fn new(req_template: DiscussionRunRequest) -> Self {
        Self { req_template }
    }
}

#[async_trait]
impl Tool for ConveneToolCouncilTool {
    fn name(&self) -> &str {
        "convene_tool_council"
    }

    fn description(&self) -> &str {
        "召集多子代理评议团（架构/安全/复用）讨论是否需要新建或迭代项目专属工具，并由主代理返回结构化裁决结论。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["topic"],
            "properties": {
                "topic": { "type": "string", "description": "待评议的工具需求或迭代痛点描述" },
                "max_rounds": { "type": "integer", "minimum": 1, "maximum": 6 }
            }
        })
    }

    fn is_concurrency_safe(&self) -> bool {
        false
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let topic = args
            .get("topic")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填参数 topic".into(),
            })?;
        let mut req = self.req_template.clone();
        req.topic = topic.to_string();
        if let Some(mr) = args.get("max_rounds").and_then(Value::as_u64) {
            req.max_rounds = (mr as u32).clamp(1, 6);
        }
        let outcome = run_discussion_with_lead(req)
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        let text = serde_json::to_string_pretty(&json!({
            "verdict": outcome.verdict,
            "transcript": outcome.transcript,
        }))
        .unwrap_or_default();
        Ok(ToolOutput {
            content: vec![ContentBlock::text(text)],
            is_error: false,
            metadata: json!({ "decision": outcome.verdict.decision.as_str() }),
            elapsed_ms: 0,
        })
    }
}
