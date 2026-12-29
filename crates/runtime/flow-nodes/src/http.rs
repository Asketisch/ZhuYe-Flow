#![deny(warnings)]
//! HTTP 请求任务执行器（`executor = "http"`）。

use std::collections::BTreeMap;
use std::str::FromStr;

use async_trait::async_trait;
#[cfg(test)]
use chrono::Utc;
use flow_protocol::{FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec};
use reqwest::Method;
use zhuye_sanitize::redact_string;

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_timeout};

/// 出站 HTTP 请求执行器。
pub struct HttpExecutor {
    client: reqwest::Client,
    allow_private: bool,
}

impl HttpExecutor {
    /// 构建可复用的 HTTP 客户端（默认拒绝私网/回环/元数据地址与自动重定向）。
    pub fn new() -> Self {
        Self::with_allow_private(flow_domain::allow_private_http_from_env())
    }

    /// 显式指定是否放行私网/回环地址（供受控内网或离线单元测试使用）。
    pub fn with_allow_private(allow_private: bool) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self {
            client,
            allow_private,
        }
    }
}

impl Default for HttpExecutor {
    fn default() -> Self {
        Self::new()
    }
}

async fn read_body_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, NodeError> {
    let mut buf = Vec::with_capacity(max_bytes.min(8192));
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| NodeError::Execution(format!("读取 HTTP 响应流失败: {e}")))?
    {
        if buf.len() + chunk.len() > max_bytes {
            return Err(NodeError::Execution(format!(
                "HTTP 响应体超出安全上限 ({max_bytes} 字节)"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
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
        let (status_code, raw_body) = if ctx.sandbox.uses_docker() {
            let cname = ctx.sandbox.container_name.as_deref().unwrap_or_default();
            let mut hdr_map = BTreeMap::new();
            if let Some(headers) = ctx
                .rendered_config
                .get("headers")
                .and_then(|v| v.as_object())
            {
                for (k, v) in headers {
                    if let Some(s) = v.as_str() {
                        hdr_map.insert(k.clone(), s.to_string());
                    }
                }
            }
            let sbx_req = flow_harness::sandbox_agent_exec::SandboxHttpRequest {
                url: url.to_string(),
                method: method_raw.clone(),
                headers: hdr_map,
                json_body: ctx.rendered_config.get("json").cloned(),
                text_body: ctx
                    .rendered_config
                    .get("body")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                timeout_secs: timeout.as_secs().max(1),
            };
            let resp = flow_harness::sandbox_agent_exec::run_http_in_docker(
                cname,
                &sbx_req,
                timeout,
                &ctx.cancel,
            )
            .await
            .map_err(|e| {
                if ctx.cancel.is_cancelled() {
                    NodeError::Cancelled
                } else {
                    NodeError::Execution(e)
                }
            })?;
            if let Some(err) = resp.error {
                return Err(NodeError::Execution(format!("沙箱 HTTP 请求失败: {err}")));
            }
            (resp.status_code, resp.body)
        } else {
            let url_owned = url.to_string();
            let allow_private = self.allow_private;
            let pinned_addrs = tokio::task::spawn_blocking(move || {
                flow_domain::validate_outbound_url(&url_owned, allow_private)
            })
            .await
            .map_err(|e| NodeError::Execution(format!("URL 校验任务失败: {e}")))?
            .map_err(NodeError::Execution)?;

            let (_, host, _) =
                flow_domain::parse_http_url_authority(url).map_err(NodeError::Execution)?;
            // 将 DNS 校验结果固定至本次请求客户端，阻断 TOCTOU DNS 重绑定攻击；构建失败时禁止降级到未固定客户端。
            let req_client = if pinned_addrs.is_empty() {
                self.client.clone()
            } else {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .resolve_to_addrs(&host, &pinned_addrs)
                    .build()
                    .map_err(|e| {
                        NodeError::Execution(format!("构建 DNS 固定 HTTP 客户端失败: {e}"))
                    })?
            };

            let mut req = req_client.request(method, url).timeout(timeout);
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
            } else if let Some(text_body) = ctx.rendered_config.get("body").and_then(|v| v.as_str())
            {
                req = req.body(text_body.to_string());
            }
            let send_fut = req.send();
            let resp = tokio::select! {
                _ = ctx.cancel.cancelled() => return Err(NodeError::Cancelled),
                res = send_fut => res.map_err(|e| NodeError::Execution(format!("HTTP 请求失败: {e}")))?,
            };
            let code = resp.status().as_u16();
            let text = tokio::select! {
                _ = ctx.cancel.cancelled() => return Err(NodeError::Cancelled),
                res = read_body_bounded(resp, flow_domain::MAX_OUTBOUND_RESPONSE_BYTES) => res?,
            };
            (code, text)
        };
        let (clean_body, body_truncated) = flow_domain::truncate_preview_utf8(
            &raw_body,
            flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
        );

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
            (200..300).contains(&status_code)
        };

        let mut ev = FlowEvent::new(
            ctx.run_id,
            Some(node.id.clone()),
            FlowEventCategory::Tool,
            "http.response",
            serde_json::json!({
                "url": redact_string(url),
                "method": method_raw,
                "status": status_code,
                "ok": expected_ok,
                "in_sandbox": ctx.sandbox.uses_docker(),
                "body_preview": clean_body,
            }),
        );
        ev.attempt = Some(ctx.attempt);
        ev.truncated = body_truncated;
        let _ = ctx.event_tx.send(ev).await;

        if !expected_ok {
            return Err(NodeError::Execution(format!(
                "HTTP 状态码 {status_code} 未达预期: {clean_body}"
            )));
        }

        // 仅对事件预览与门禁摘要截断；节点 outputs.body 与 JSON 解析使用受上限保护的完整 raw_body。
        let mut outputs = BTreeMap::new();
        outputs.insert("status".to_string(), serde_json::json!(status_code));
        outputs.insert("body".to_string(), serde_json::json!(raw_body));
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw_body) {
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
            capability_request: None,
            subflow_request: None,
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
            sandbox: None,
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
                    capability_policy: None,
                    subflow_policy: None,
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                rules: BTreeMap::new(),
                toolhub_tools: BTreeMap::new(),
                runtime_profiles: Default::default(),
                sandbox_profiles: Default::default(),
                frozen_at: Utc::now(),
            },
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join(".scratch"),
            artifact_root_dir: None,
            sandbox: crate::ActiveSandbox::from_spec(&Default::default(), dir.path()),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };
        let out = HttpExecutor::with_allow_private(true)
            .execute(&node, ctx)
            .await
            .unwrap();
        assert_eq!(out.outputs.get("status").unwrap(), &serde_json::json!(201));
        assert_eq!(out.outputs["json"]["accepted"], serde_json::json!(true));
    }

    #[tokio::test]
    async fn http_executor_blocks_loopback_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel(8);
        let node = NodeSpec {
            id: "http_ssrf".to_string(),
            title: "SSRF".to_string(),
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
            sandbox: None,
        };
        let ctx = NodeRunContext {
            run_id: uuid::Uuid::new_v4(),
            attempt: 1,
            rendered_config: serde_json::json!({ "url": "http://169.254.169.254/latest/meta-data/" }),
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
                    capability_policy: None,
                    subflow_policy: None,
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                rules: BTreeMap::new(),
                toolhub_tools: BTreeMap::new(),
                runtime_profiles: Default::default(),
                sandbox_profiles: Default::default(),
                frozen_at: Utc::now(),
            },
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join(".scratch"),
            artifact_root_dir: None,
            sandbox: crate::ActiveSandbox::from_spec(&Default::default(), dir.path()),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };
        let err = HttpExecutor::with_allow_private(false)
            .execute(&node, ctx)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("私网") || err.to_string().contains("元数据"));
    }
}
