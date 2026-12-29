#![deny(warnings)]
//! 注入给 `ZhuYe` 原生引擎的 ToolHub 发现与动态能力扩展宿主工具。
//!
//! - `toolhub_search`：在请求造新工具之前先检索内置 ToolHub 已有可复用工具。
//! - `request_capability_extension`：提交结构化新工具需求（或复用现成工具热挂载请求），
//!   由 `flow-engine` 触发独立 `builtin-tool-forge` 工作流完成审核、规划、制作、测试与发布。

use std::sync::Arc;

use async_trait::async_trait;
use flow_protocol::{
    CapabilityExtensionMode, CapabilityRequestPayload, ToolHubCatalogEntry, ToolRuntimeKind,
    ToolTestCase,
};
use serde_json::{Value, json};
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_tools::{Tool, ToolContext};

use crate::CapabilityRequestSink;

/// 检索内置 ToolHub 已有工具目录的只读宿主工具。
pub struct ToolHubSearchTool {
    catalog: Vec<ToolHubCatalogEntry>,
}

impl ToolHubSearchTool {
    pub fn new(catalog: Vec<ToolHubCatalogEntry>) -> Self {
        Self { catalog }
    }
}

#[async_trait]
impl Tool for ToolHubSearchTool {
    fn name(&self) -> &str {
        "toolhub_search"
    }

    fn description(&self) -> &str {
        "按关键词、分类、标签或运行时形态检索内置 ToolHub 中已发布的稳定工具，避免重复造轮子。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "搜索关键词（匹配 key、名称、描述或标签）" },
                "category": { "type": "string", "description": "按分类过滤，例如 data / content / integration / code" },
                "tag": { "type": "string", "description": "按标签过滤" },
                "runtime_kind": { "type": "string", "enum": ["script", "http_template", "composite", "mcp_adapter", "wasm"] }
            }
        })
    }

    fn is_concurrency_safe(&self) -> bool {
        true
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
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
        let rt = args
            .get("runtime_kind")
            .and_then(|v| v.as_str())
            .and_then(ToolRuntimeKind::parse);

        let hits: Vec<&ToolHubCatalogEntry> = self
            .catalog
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
                if let Some(rk) = rt
                    && e.runtime_kind != rk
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

        let text = serde_json::to_string_pretty(&json!({
            "total": hits.len(),
            "items": hits,
        }))
        .unwrap_or_else(|_| "{}".to_string());
        Ok(ToolOutput {
            content: vec![ContentBlock::text(text)],
            is_error: false,
            metadata: json!({ "hits": hits.len() }),
            elapsed_ms: 0,
        })
    }
}

/// 发起动态能力扩展请求（触发独立造工具工作流或热挂载已有工具）的宿主工具。
pub struct RequestCapabilityExtensionTool {
    sink: Arc<dyn CapabilityRequestSink>,
}

impl RequestCapabilityExtensionTool {
    pub fn new(sink: Arc<dyn CapabilityRequestSink>) -> Self {
        Self { sink }
    }
}

#[async_trait]
impl Tool for RequestCapabilityExtensionTool {
    fn name(&self) -> &str {
        "request_capability_extension"
    }

    fn description(&self) -> &str {
        "当遇到需要新工具解决/简化复杂问题或动态组装内容且 ToolHub 中无现成工具时，提交结构化能力扩展请求以触发独立造工具工作流（审核需求→规划→审批→实现→测试→发布入 ToolHub）。若已检索到现成工具可填 reuse_existing_key 直接热挂载。"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["title", "problem_statement"],
            "properties": {
                "title": { "type": "string", "description": "工具需求标题" },
                "problem_statement": { "type": "string", "description": "当前遇到的复杂问题或需要动态组装内容的详细说明" },
                "desired_tool_key": { "type": "string", "description": "期望工具 slug，如 csv-normalizer" },
                "suggested_runtime": { "type": "string", "enum": ["script", "http_template", "composite", "mcp_adapter", "wasm"] },
                "input_schema": { "type": "object", "description": "期望入参 JSON Schema" },
                "expected_output": { "type": "string", "description": "期望输出结构说明" },
                "sample_cases": { "type": "array", "items": { "type": "object" } },
                "reuse_existing_key": { "type": "string", "description": "若复用 ToolHub 已有已发布工具，填写其 key 即可直接热挂载" },
                "mode": { "type": "string", "enum": ["wait_and_resume", "async"] }
            }
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填字段 title".to_string(),
            })?
            .to_string();
        let problem_statement = args
            .get("problem_statement")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ToolError::InvalidArgs {
                message: "缺少必填字段 problem_statement".to_string(),
            })?
            .to_string();
        let desired_tool_key = args
            .get("desired_tool_key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let suggested_runtime = args
            .get("suggested_runtime")
            .and_then(|v| v.as_str())
            .and_then(ToolRuntimeKind::parse);
        let input_schema = args.get("input_schema").cloned().filter(|v| v.is_object());
        let expected_output = args
            .get("expected_output")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let sample_cases: Vec<ToolTestCase> = args
            .get("sample_cases")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| ToolError::InvalidArgs {
                message: format!("sample_cases 解析失败: {e}"),
            })?
            .unwrap_or_default();
        let reuse_existing_key = args
            .get("reuse_existing_key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .and_then(CapabilityExtensionMode::parse);

        let payload = CapabilityRequestPayload {
            title,
            problem_statement,
            desired_tool_key,
            suggested_runtime,
            input_schema,
            expected_output,
            sample_cases,
            reuse_existing_key,
            mode,
            ..Default::default()
        };
        self.sink
            .submit(payload.clone())
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;

        let stop_turn = mode != Some(CapabilityExtensionMode::Async);
        let serialized = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        Ok(ToolOutput {
            content: vec![ContentBlock::text(format!(
                "已登记动态能力扩展请求，引擎将按策略触发独立造工具工作流或热挂载已有工具: {serialized}"
            ))],
            is_error: false,
            metadata: json!({
                "recorded": true,
                "stop_turn": stop_turn,
            }),
            elapsed_ms: 0,
        })
    }
}

/// 将 `toolhub_search`、`request_capability_extension` 及节点绑定的 ToolHub 工具统一注册到 `ZhuYe` 工具表。
pub fn register_toolhub_tools_for_native(
    inv: &crate::HarnessInvocation,
    tools_reg: &zhuye_tools::ToolRegistry,
) {
    if !inv.toolhub_catalog.is_empty() || inv.allow_dynamic_tool_request {
        tools_reg.register_with_source(
            zhuye_tools::ToolSource::Runtime,
            Arc::new(ToolHubSearchTool::new(inv.toolhub_catalog.clone())),
        );
    }
    if inv.allow_dynamic_tool_request
        && let Some(cap_sink) = &inv.capability_sink
    {
        tools_reg.register_with_source(
            zhuye_tools::ToolSource::Runtime,
            Arc::new(RequestCapabilityExtensionTool::new(cap_sink.clone())),
        );
    }
    if !inv.toolhub_tools.is_empty() {
        let th_ctx = crate::toolhub_runtime::ToolHubExecContext {
            workspace_dir: inv.workspace_dir.clone(),
            scratch_dir: inv.scratch_dir.clone(),
            env: inv.env.clone(),
            docker_container: inv.docker_container.clone(),
            available_tools: inv
                .toolhub_tools
                .iter()
                .map(|t| (t.key.clone(), t.clone()))
                .collect(),
            available_mcps: inv
                .mcp_servers
                .iter()
                .map(|m| (m.key.clone(), m.clone()))
                .collect(),
            artifact_root_dir: inv.artifact_root_dir.clone(),
            cancel: inv.cancel.clone(),
            depth: 0,
        };
        for tool in
            crate::toolhub_runtime::bridge::build_toolhub_native_tools(&inv.toolhub_tools, &th_ctx)
        {
            tools_reg.register_with_source(zhuye_tools::ToolSource::Runtime, tool);
        }
    }
}
