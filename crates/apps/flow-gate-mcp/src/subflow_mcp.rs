#![deny(warnings)]
//! `flow-gate-mcp` 的通用子工作流调用工具扩展模块（零反向 HTTP）。

use flow_protocol::DynamicSubflowPayload;
use serde_json::{Value, json};

/// 追加 `invoke_subworkflow` MCP 工具定义。
pub fn append_subflow_tool_def(tools: &mut Vec<Value>, has_subflow_file: bool) {
    if !has_subflow_file {
        return;
    }
    tools.push(json!({
        "name": "invoke_subworkflow",
        "description": "动态调用另一个已注册工作流作为子工作流。当 wait_and_resume=true（默认）时挂起父流，子流结束后自动唤醒续跑。",
        "inputSchema": {
            "type": "object",
            "required": ["workflow_ref"],
            "properties": {
                "workflow_ref": { "type": "string" },
                "version_pin": { "type": "integer" },
                "inputs": { "type": "object" },
                "wait_and_resume": { "type": "boolean" },
                "on_failure": { "type": "string", "enum": ["fail", "fallback_approval", "continue_with_error"] },
                "sandbox_policy": { "type": "string", "enum": ["isolate", "share_parent", "seed_from_parent"] },
                "output_mapping": { "type": "object" },
                "reason": { "type": "string" }
            }
        }
    }));
}

/// 校验并解析 `invoke_subworkflow` 入参。
pub fn parse_subflow_request(args: Value) -> Result<DynamicSubflowPayload, String> {
    let req: DynamicSubflowPayload =
        serde_json::from_value(args).map_err(|e| format!("子工作流调用参数解析失败: {e}"))?;
    if req.workflow_ref.trim().is_empty() {
        return Err("workflow_ref 不能为空".to_string());
    }
    Ok(req)
}
