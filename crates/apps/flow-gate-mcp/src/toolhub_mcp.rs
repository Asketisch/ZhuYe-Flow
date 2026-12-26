#![deny(warnings)]
//! `flow-gate-mcp` 的 ToolHub 搜索与动态能力扩展工具扩展模块（零反向 HTTP）。

use std::path::Path;

use flow_protocol::{CapabilityRequestPayload, ToolHubCatalogEntry};
use serde_json::{Value, json};

/// 从本地快照文件加载 ToolHub 工具摘要目录。
pub fn load_toolhub_catalog(path: Option<&Path>) -> Vec<ToolHubCatalogEntry> {
    let Some(p) = path else {
        return Vec::new();
    };
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 附加 ToolHub 相关 MCP 工具定义。
pub fn append_toolhub_tool_defs(
    tools: &mut Vec<Value>,
    has_catalog: bool,
    has_capability_file: bool,
) {
    if has_catalog || has_capability_file {
        tools.push(json!({
            "name": "toolhub_search",
            "description": "检索内置 ToolHub 中已发布的稳定工具，避免重复造轮子。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "category": { "type": "string" },
                    "tag": { "type": "string" }
                }
            }
        }));
    }
    if has_capability_file {
        tools.push(json!({
            "name": "request_capability_extension",
            "description": "提交结构化新工具研发需求（或指定 reuse_existing_key 热挂载已有工具），触发独立造工具工作流。",
            "inputSchema": {
                "type": "object",
                "required": ["title", "problem_statement"],
                "properties": {
                    "title": { "type": "string" },
                    "problem_statement": { "type": "string" },
                    "desired_tool_key": { "type": "string" },
                    "suggested_runtime": { "type": "string", "enum": ["script", "http_template", "composite", "mcp_adapter", "wasm"] },
                    "input_schema": { "type": "object" },
                    "expected_output": { "type": "string" },
                    "sample_cases": { "type": "array", "items": { "type": "object" } },
                    "reuse_existing_key": { "type": "string" },
                    "mode": { "type": "string", "enum": ["wait_and_resume", "async"] }
                }
            }
        }));
    }
}

/// 处理 `toolhub_search` 工具调用。
pub fn handle_toolhub_search(catalog: &[ToolHubCatalogEntry], args: &Value) -> Value {
    let q = args
        .get("query")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let cat = args
        .get("category")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let tag = args
        .get("tag")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let hits: Vec<&ToolHubCatalogEntry> = catalog
        .iter()
        .filter(|e| {
            if let Some(c) = cat
                && !e.category.eq_ignore_ascii_case(c)
            {
                return false;
            }
            if let Some(t) = tag
                && !e.tags.iter().any(|x| x.eq_ignore_ascii_case(t))
            {
                return false;
            }
            if let Some(ref needle) = q {
                let hay = format!(
                    "{} {} {} {}",
                    e.key,
                    e.name,
                    e.description,
                    e.tags.join(" ")
                )
                .to_ascii_lowercase();
                if !hay.contains(needle) {
                    return false;
                }
            }
            true
        })
        .take(25)
        .collect();
    let text = serde_json::to_string_pretty(&json!({ "total": hits.len(), "items": hits }))
        .unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

/// 校验并解析 `request_capability_extension` 入参。
pub fn parse_capability_request(args: Value) -> Result<CapabilityRequestPayload, String> {
    let req: CapabilityRequestPayload =
        serde_json::from_value(args).map_err(|e| format!("能力扩展参数解析失败: {e}"))?;
    if req.title.trim().is_empty() || req.problem_statement.trim().is_empty() {
        return Err("title 与 problem_statement 不能为空".to_string());
    }
    Ok(req)
}
