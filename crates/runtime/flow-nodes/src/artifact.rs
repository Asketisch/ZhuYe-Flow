#![deny(warnings)]
//! 产物读写与校验执行器（`executor = "artifact"`）。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_protocol::{GateDecision, GateResult, NodeSpec};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_workspace_rel_path};

fn hex_sha256(bytes: &[u8]) -> String {
    let raw = Sha256::digest(bytes);
    let mut hex = String::with_capacity(raw.len() * 2);
    for b in raw.as_slice() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// 工作区产物生成、读取与哈希摘要执行器。
pub struct ArtifactExecutor;

#[async_trait]
impl NodeExecutor for ArtifactExecutor {
    fn kind(&self) -> &'static str {
        "artifact"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let action = ctx
            .rendered_config
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("collect");

        let mut outputs = BTreeMap::new();

        match action {
            "write" => {
                let path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("artifact write 缺少 path".to_string())
                    })?;
                let content = ctx
                    .rendered_config
                    .get("content")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("artifact write 缺少 content".to_string())
                    })?;
                let full_path = resolve_workspace_rel_path(&ctx.workspace_dir, path)?;
                if let Some(parent) = full_path.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(&full_path, content.as_bytes()).await?;
                let digest = hex_sha256(content.as_bytes());
                outputs.insert("path".to_string(), serde_json::json!(path));
                outputs.insert("sha256".to_string(), serde_json::json!(digest));
                outputs.insert("size_bytes".to_string(), serde_json::json!(content.len()));
            }
            "read" => {
                let path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("artifact read 缺少 path".to_string())
                    })?;
                let full_path = resolve_workspace_rel_path(&ctx.workspace_dir, path)?;
                let bytes = tokio::fs::read(&full_path)
                    .await
                    .map_err(|e| NodeError::Execution(format!("读取产物 `{path}` 失败: {e}")))?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                    outputs.insert("json".to_string(), parsed);
                }
                outputs.insert("path".to_string(), serde_json::json!(path));
                outputs.insert("content".to_string(), serde_json::json!(text));
            }
            "collect" => {
                let mut collected = Vec::new();
                for contract in &node.artifact_outputs {
                    let full_path = resolve_workspace_rel_path(&ctx.workspace_dir, &contract.path)?;
                    match tokio::fs::read(&full_path).await {
                        Ok(bytes) => {
                            let digest = hex_sha256(&bytes);
                            collected.push(serde_json::json!({
                                "name": contract.name,
                                "path": contract.path,
                                "sha256": digest,
                                "size_bytes": bytes.len(),
                                "exists": true,
                            }));
                        }
                        Err(_) if !contract.required => {
                            collected.push(serde_json::json!({
                                "name": contract.name,
                                "path": contract.path,
                                "exists": false,
                            }));
                        }
                        Err(e) => {
                            return Err(NodeError::Execution(format!(
                                "必填产物 `{}`（{}）缺失: {e}",
                                contract.name, contract.path
                            )));
                        }
                    }
                }
                outputs.insert("artifacts".to_string(), serde_json::json!(collected));
            }
            other => {
                return Err(NodeError::InvalidConfig(format!(
                    "不支持的 artifact action: {other}"
                )));
            }
        }

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: format!("artifact.{action} 完成"),
                action_required: None,
                summary: None,
                findings: vec![],
                route: vec![],
            }),
            usage: Default::default(),
        })
    }
}
