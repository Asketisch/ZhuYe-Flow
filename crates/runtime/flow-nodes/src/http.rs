#![deny(warnings)]
//! HTTP 请求任务执行器（`executor = "http"`）。

use std::collections::BTreeMap;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::Utc;
use flow_protocol::{FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec};
use reqwest::Method;
use zhuye_sanitize::redact_string;

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_timeout};

/// 出站 HTTP 请求执行器。
pub struct HttpExecutor {
    client: reqwest::Client,
}

impl HttpExecutor {
    /// 构建可复用的 HTTP 客户端。
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

impl Default for HttpExecutor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl NodeExecutor for HttpExecutor {
    fn kind(&self) -> &'static str {
        "http"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let url = ctx
            .rendered_config
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| NodeError::InvalidConfig(format!("http 节点 {} 缺少 url", node.id)))?;

        let method_raw = ctx
            .rendered_config
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let method = Method::from_str(&method_raw)
            .map_err(|e| NodeError::InvalidConfig(format!("非法 HTTP 方法 {method_raw}: {e}")))?;

        let timeout = resolve_timeout(node, 60);
        let mut req = self.client.request(method, url).timeout(timeout);

        if let Some(headers) = ctx
            .rendered_config
            .get("headers")
            .and_then(|v| v.as_object())
        {
            for (k, v) in headers {
                if let Some(s) = v.as_str() {
                    req = req.header(k, s);
                }
            }
        }

        if let Some(json_body) = ctx.rendered_config.get("json") {
            req = req.json(json_body);
        } else if let Some(text_body) = ctx.rendered_config.get("body").and_then(|v| v.as_str()) {
            req = req.body(text_body.to_string());
        }

        let send_fut = req.send();
        let resp = tokio::select! {
            _ = ctx.cancel.cancelled() => return Err(NodeError::Cancelled),
            res = send_fut => res.map_err(|e| NodeError::Execution(format!("HTTP 请求失败: {e}")))?,
        };

        let status = resp.status();
        let status_code = status.as_u16();
        let raw_body = resp
            .text()
            .await
            .map_err(|e| NodeError::Execution(format!("读取 HTTP 响应失败: {e}")))?;
        let clean_body = redact_string(&raw_body);

        let expected_ok = if let Some(arr) = ctx
            .rendered_config
            .get("expected_status")
            .and_then(|v| v.as_array())
        {
            arr.iter()
                .filter_map(|v| v.as_u64())
                .any(|c| c == u64::from(status_code))
        } else if let Some(code) = ctx
            .rendered_config
            .get("expected_status")
            .and_then(|v| v.as_u64())
        {
            code == u64::from(status_code)
        } else {
            status.is_success()
        };

        let _ = ctx
            .event_tx
            .send(FlowEvent {
                seq: 0,
                run_id: ctx.run_id,
                node_id: Some(node.id.clone()),
                category: FlowEventCategory::Tool,
                event_type: "http.response".to_string(),
                payload: serde_json::json!({
                    "url": redact_string(url),
                    "status": status_code,
                    "ok": expected_ok,
                }),
                timestamp: Utc::now(),
            })
            .await;

        if !expected_ok {
            return Err(NodeError::Execution(format!(
                "HTTP 状态码 {status_code} 未达预期: {clean_body}"
            )));
        }

        let mut outputs = BTreeMap::new();
        outputs.insert("status".to_string(), serde_json::json!(status_code));
        outputs.insert("body".to_string(), serde_json::json!(clean_body.clone()));
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&clean_body) {
            outputs.insert("json".to_string(), parsed);
        }

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: format!("HTTP {status_code} 响应正常"),
                summary: Some(clean_body),
                ..Default::default()
            }),
            usage: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flow_harness::HarnessRegistry;
    use flow_protocol::{NodeKind, WorkflowIr, WorkflowSnapshot};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[tokio::test]
    async fn http_executor_parses_json_response() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(serde_json::json!({ "accepted": true })),
            )
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel(8);
        let node = NodeSpec {
            id: "http1".to_string(),
            title: "Webhook".to_string(),
            kind: NodeKind::Task {
                executor: "http".to_string(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
        };
        let ctx = NodeRunContext {
            run_id: uuid::Uuid::new_v4(),
            attempt: 1,
            rendered_config: serde_json::json!({
                "url": format!("{}/hook", server.uri()),
                "method": "POST",
                "json": { "hello": "world" },
                "expected_status": [200, 201],
            }),
            workflow_vars: BTreeMap::new(),
            env: BTreeMap::new(),
            snapshot: WorkflowSnapshot {
                workflow: WorkflowIr {
                    schema_version: "v1".to_string(),
                    key: "test".to_string(),
                    name: "test".to_string(),
                    description: String::new(),
                    extends: None,
                    metadata: Default::default(),
                    requirements: vec![],
                    defaults: BTreeMap::new(),
                    sandbox: Default::default(),
                    nodes: vec![],
                    edges: vec![],
                    finally_nodes: vec![],
                    manager: None,
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                rules: BTreeMap::new(),
                frozen_at: Utc::now(),
            },
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join(".scratch"),
            sandbox: crate::ActiveSandbox::from_spec(&Default::default(), dir.path()),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };
        let out = HttpExecutor::new().execute(&node, ctx).await.unwrap();
        assert_eq!(out.outputs.get("status").unwrap(), &serde_json::json!(201));
        assert_eq!(out.outputs["json"]["accepted"], serde_json::json!(true));
    }
}
