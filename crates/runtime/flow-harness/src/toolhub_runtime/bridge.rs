#![deny(warnings)]
//! 将 ToolHub 工具桥接为 `ZhuYe` 原生 [`zhuye_tools::Tool`] 实例，供 Agent 节点直接调用。

use std::sync::Arc;

use async_trait::async_trait;
use flow_protocol::ToolHubSpec;
use serde_json::{Value, json};
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_tools::{Tool, ToolContext};

use super::{ToolHubExecContext, execute_toolhub_spec};

/// 包装单个 ToolHub 规格为原生 `ZhuYe` 工具（命名规则 `toolhub__<safe_key>`）。
pub struct ToolHubNativeTool {
    exposed_name: String,
    spec: ToolHubSpec,
    exec_ctx: ToolHubExecContext,
}

impl ToolHubNativeTool {
    /// 构造桥接实例。
    pub fn new(spec: ToolHubSpec, exec_ctx: ToolHubExecContext) -> Self {
        let safe_key: String = spec
            .key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Self {
            exposed_name: format!("toolhub__{safe_key}"),
            spec,
            exec_ctx,
        }
    }
}

#[async_trait]
impl Tool for ToolHubNativeTool {
    fn name(&self) -> &str {
        &self.exposed_name
    }

    fn description(&self) -> &str {
        if self.spec.description.trim().is_empty() {
            &self.spec.name
        } else {
            &self.spec.description
        }
    }

    fn parameters_schema(&self) -> Value {
        self.spec.input_schema.clone()
    }

    fn is_read_only(&self) -> bool {
        self.spec.readonly
    }

    fn is_concurrency_safe(&self) -> bool {
        self.spec.readonly
    }

    fn required_permission(&self) -> PermissionMode {
        if self.spec.readonly {
            PermissionMode::Auto
        } else {
            PermissionMode::Prompt
        }
    }

    async fn execute(&self, ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let mut child_ctx = self.exec_ctx.clone();
        let linked = self.exec_ctx.cancel.child_token();
        child_ctx.cancel = linked.clone();
        let res = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                linked.cancel();
                super::ToolHubExecResult::err("工具调用已取消", 0)
            }
            r = execute_toolhub_spec(&self.spec, args, &child_ctx) => r,
        };
        Ok(ToolOutput {
            content: vec![ContentBlock::text(res.output_text)],
            is_error: !res.ok,
            metadata: json!({
                "toolhub_key": self.spec.key,
                "version": self.spec.version,
                "runtime_kind": self.spec.runtime.kind().as_str(),
                "ok": res.ok,
            }),
            elapsed_ms: res.duration_ms,
        })
    }
}

/// 批量将节点绑定的 ToolHub 规格集合构建为 `ZhuYe` 工具实例。
pub fn build_toolhub_native_tools(
    specs: &[ToolHubSpec],
    exec_ctx: &ToolHubExecContext,
) -> Vec<Arc<dyn Tool>> {
    specs
        .iter()
        .map(|spec| -> Arc<dyn Tool> {
            Arc::new(ToolHubNativeTool::new(spec.clone(), exec_ctx.clone()))
        })
        .collect()
}
