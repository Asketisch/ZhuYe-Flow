//! MCP Server 运行时桥接器与健康探测客户端。
//!
//! 同时支持 Stdio 子进程与 Streamable HTTP JSON-RPC 2.0 传输协议，
//! 可直接将外部 MCP 工具挂载至 `ZhuYeNativeHarness`，也供目录健康探针调用。

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flow_protocol::{McpServerSpec, McpTransport};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use zhuye_protocol::{ContentBlock, PermissionMode, ToolError, ToolOutput};
use zhuye_sanitize::redact_string;
use zhuye_tools::{Tool, ToolContext};

/// 探测所得的单个 MCP 工具描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolSummary {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// 在给定环境中探测指定 MCP Server，返回其暴露的工具目录列表。
pub async fn probe_mcp_server(
    spec: &McpServerSpec,
    extra_env: &BTreeMap<String, String>,
) -> Result<Vec<McpToolSummary>, String> {
    let list_val = match &spec.transport {
        McpTransport::Stdio { command, args, env } => {
            let mut merged = extra_env.clone();
            for (k, v) in env {
                merged.insert(k.clone(), v.clone());
            }
            stdio_rpc(
                command,
                args,
                &merged,
                "tools/list",
                json!({}),
                Duration::from_secs(15),
            )
            .await?
        }
        McpTransport::StreamableHttp { url, headers } => {
            http_rpc(
                url,
                headers,
                "tools/list",
                json!({}),
                Duration::from_secs(15),
            )
            .await?
        }
    };

    let arr = list_val
        .get("tools")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "MCP tools/list 响应缺少 tools 数组".to_string())?;

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
            out.push(McpToolSummary {
                name: name.to_string(),
                description: item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                input_schema: item
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object" })),
            });
        }
    }
    Ok(out)
}

/// 将快照内关联的 MCP Server 桥接为 `ZhuYe` 原生 [`Tool`] 实例集合（连接失败仅记录告警并跳过）。
pub async fn build_tools_for_servers(
    servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
) -> Vec<Arc<dyn Tool>> {
    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
    for spec in servers {
        match probe_mcp_server(spec, extra_env).await {
            Ok(summaries) => {
                for item in summaries {
                    let safe_srv = sanitize_ident(&spec.key);
                    let safe_tool = sanitize_ident(&item.name);
                    let full_name = format!("mcp__{safe_srv}__{safe_tool}");
                    tools.push(Arc::new(McpBridgedTool {
                        exposed_name: full_name,
                        remote_tool_name: item.name,
                        description: if item.description.is_empty() {
                            format!("调用 MCP `{}` 工具", spec.name)
                        } else {
                            item.description
                        },
                        parameters_schema: item.input_schema,
                        spec: spec.clone(),
                        extra_env: extra_env.clone(),
                    }));
                }
            }
            Err(err) => {
                tracing::warn!(mcp_key = %spec.key, error = %err, "MCP 工具发现失败，已跳过装载");
            }
        }
    }
    tools
}

fn sanitize_ident(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

struct McpBridgedTool {
    exposed_name: String,
    remote_tool_name: String,
    description: String,
    parameters_schema: Value,
    spec: McpServerSpec,
    extra_env: BTreeMap<String, String>,
}

#[async_trait]
impl Tool for McpBridgedTool {
    fn name(&self) -> &str {
        &self.exposed_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> Value {
        self.parameters_schema.clone()
    }

    fn required_permission(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    async fn execute(&self, _ctx: ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let params = json!({
            "name": self.remote_tool_name,
            "arguments": args,
        });
        let timeout = Duration::from_secs(60);
        let res = match &self.spec.transport {
            McpTransport::Stdio { command, args, env } => {
                let mut merged = self.extra_env.clone();
                for (k, v) in env {
                    merged.insert(k.clone(), v.clone());
                }
                stdio_rpc(command, args, &merged, "tools/call", params, timeout).await
            }
            McpTransport::StreamableHttp { url, headers } => {
                http_rpc(url, headers, "tools/call", params, timeout).await
            }
        }
        .map_err(|message| ToolError::Execution(redact_string(&message)))?;

        let is_err = res
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let text = if let Some(blocks) = res.get("content").and_then(|v| v.as_array()) {
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(|v| v.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            serde_json::to_string_pretty(&res).unwrap_or_default()
        };

        Ok(ToolOutput {
            content: vec![ContentBlock::text(redact_string(&text))],
            is_error: is_err,
            metadata: json!({ "mcp_server": self.spec.key, "tool": self.remote_tool_name }),
            elapsed_ms: 0,
        })
    }
}

async fn stdio_rpc(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let mut cmd = Command::new(command);
    cmd.args(args)
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 stdio MCP 进程 `{command}` 失败: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("stdio MCP 缺少 stdin")?;
    let stdout = child.stdout.take().ok_or("stdio MCP 缺少 stdout")?;

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "zhuye-flow", "version": "0.1.0" }
        }
    });
    let init_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    let payload = format!("{init_req}\n{init_notif}\n{call_req}\n");
    stdin
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| format!("写入 stdio MCP 请求失败: {e}"))?;
    let _ = stdin.flush().await;
    drop(stdin);

    let mut lines = BufReader::new(stdout).lines();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => {
                let _ = child.kill().await;
                return Err(format!("MCP `{method}` 调用超时"));
            }
            res = lines.next_line() => {
                let line = res
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "MCP 进程未返回 id=2 响应就提前退出".to_string())?;
                if let Ok(val) = serde_json::from_str::<Value>(&line)
                    && val.get("id").and_then(|v| v.as_i64()) == Some(2)
                {
                    let _ = child.kill().await;
                    if let Some(err) = val.get("error") {
                        return Err(format!("MCP 返回错误: {err}"));
                    }
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
    }
}

async fn http_rpc(
    url: &str,
    headers: &BTreeMap<String, String>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params
    });
    let mut req = client
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&body);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求 HTTP MCP `{url}` 失败: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP MCP 返回状态码 {status}: {raw}"));
    }
    let val: Value = serde_json::from_str(raw.trim())
        .or_else(|_| {
            raw.lines()
                .filter_map(|l| l.strip_prefix("data:"))
                .find_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
                .ok_or_else(|| serde_json::Error::io(std::io::Error::other("无效 JSON/SSE")))
        })
        .map_err(|e| format!("解析 HTTP MCP 响应失败: {e}"))?;
    if let Some(err) = val.get("error") {
        return Err(format!("HTTP MCP 返回错误: {err}"));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}
