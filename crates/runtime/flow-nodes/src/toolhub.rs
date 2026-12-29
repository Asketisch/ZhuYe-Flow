#![deny(warnings)]
//! 确定性 ToolHub 工具调用执行器（`executor = "toolhub"`）。
//!
//! 允许工作流中的确定性 Task 节点无需经过 LLM，直接调用内置 ToolHub 中的
//! `script` / `http_template` / `composite` / `mcp_adapter` / `wasm` 工具。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_harness::toolhub_runtime::{ToolHubExecContext, execute_toolhub_spec};
use flow_protocol::{GateDecision, GateResult, NodeSpec, TokenUsage};
use serde_json::json;

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext};

/// `executor = "toolhub"` 确定性任务节点执行器。
pub struct ToolHubExecExecutor;

#[async_trait]
impl NodeExecutor for ToolHubExecExecutor {
    fn kind(&self) -> &'static str {
        "toolhub"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let tool_key = ctx
            .rendered_config
            .get("tool_key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                NodeError::InvalidConfig(format!("toolhub 节点 `{}` 缺少 config.tool_key", node.id))
            })?;

        let spec = ctx.snapshot.toolhub_tools.get(tool_key).ok_or_else(|| {
            NodeError::InvalidConfig(format!(
                "toolhub 节点 `{}` 引用的工具 `{tool_key}` 未在工作流快照中冻结",
                node.id
            ))
        })?;

        if let Some(pin) = ctx
            .rendered_config
            .get("version")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && spec.version != pin
        {
            return Err(NodeError::InvalidConfig(format!(
                "toolhub 节点 `{}` 锁定版本 `{tool_key}@{pin}`，但快照版本为 `{}`",
                node.id, spec.version
            )));
        }

        let input = ctx
            .rendered_config
            .get("input")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let th_ctx = ToolHubExecContext {
            workspace_dir: ctx.workspace_dir.clone(),
            scratch_dir: ctx.scratch_dir.clone(),
            env: ctx.env.clone(),
            docker_container: ctx.sandbox.container_name.clone(),
            available_tools: ctx.snapshot.toolhub_tools.clone(),
            available_mcps: ctx.snapshot.mcp_servers.clone(),
            artifact_root_dir: ctx.artifact_root_dir.clone(),
            cancel: ctx.cancel.clone(),
            depth: 0,
        };

        let res = execute_toolhub_spec(spec, input, &th_ctx).await;

        let mut outputs = BTreeMap::new();
        outputs.insert("tool_key".to_string(), json!(spec.key));
        outputs.insert("version".to_string(), json!(spec.version));
        outputs.insert(
            "runtime_kind".to_string(),
            json!(spec.runtime.kind().as_str()),
        );
        outputs.insert("ok".to_string(), json!(res.ok));
        outputs.insert("output_text".to_string(), json!(res.output_text));
        if let Some(j) = res.output_json {
            outputs.insert("output_json".to_string(), j);
        }
        if let Some(stderr) = res.stderr {
            outputs.insert("stderr".to_string(), json!(stderr));
        }

        let gate = GateResult {
            decision: if res.ok {
                GateDecision::Pass
            } else {
                GateDecision::Fail
            },
            reason: if res.ok {
                format!("ToolHub 工具 `{}@{}` 执行成功", spec.key, spec.version)
            } else {
                res.error
                    .unwrap_or_else(|| format!("ToolHub 工具 `{}` 执行失败", spec.key))
            },
            ..Default::default()
        };

        Ok(NodeOutput {
            outputs,
            gate_result: Some(gate),
            usage: TokenUsage::default(),
            capability_request: None,
            subflow_request: None,
        })
    }
}

/// 从工作区读取并解析 `.toolhub-build/<key>/tool.toml`（同时兼容 JSON 格式），供校验与发布节点共用。
pub async fn load_toolhub_manifest_from_workspace(
    workspace_dir: &std::path::Path,
    manifest_rel: &str,
) -> Result<(flow_protocol::ToolHubSpec, std::path::PathBuf), NodeError> {
    let full = crate::resolve_workspace_rel_path(workspace_dir, manifest_rel)?;
    let raw = tokio::fs::read_to_string(&full)
        .await
        .map_err(|e| NodeError::Execution(format!("读取工具清单 `{manifest_rel}` 失败: {e}")))?;
    let spec: flow_protocol::ToolHubSpec = if manifest_rel.ends_with(".json") {
        serde_json::from_str(&raw)
            .map_err(|e| NodeError::InvalidConfig(format!("解析 JSON 工具清单失败: {e}")))?
    } else {
        toml::from_str(&raw)
            .map_err(|e| NodeError::InvalidConfig(format!("解析 TOML 工具清单失败: {e}")))?
    };
    Ok((spec, full))
}
