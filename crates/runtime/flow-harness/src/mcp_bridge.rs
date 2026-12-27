//! MCP Server 运行时桥接器与健康探测客户端。
//!
//! 同时支持 Stdio 子进程与 Streamable HTTP JSON-RPC 2.0 传输协议，
//! 可直接将外部 MCP 工具挂载至 `ZhuYeNativeHarness`，也供目录健康探针调用。

use std::collections::BTreeMap;
use std::path::PathBuf;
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

use crate::mcp_http::http_rpc;

/// Stdio 子进程可安全继承的最小宿主机基础环境变量集合（绝不透传数据库或主密钥）。
const SAFE_BASE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TZ",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// RAII 临时文件清理守卫，确保容器 `--env-file` 异常退出时仍被删除。
struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// 探测所得的单个 MCP 工具描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolSummary {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// 在宿主机或容器上下文中探测指定 MCP Server，返回其暴露的工具目录列表。
pub async fn probe_mcp_server_in_context(
    spec: &McpServerSpec,
    extra_env: &BTreeMap<String, String>,
    docker_container: Option<&str>,
) -> Result<Vec<McpToolSummary>, String> {
    let list_val = match &spec.transport {
        McpTransport::Stdio { command, args, env } => {
            let scoped = resolve_scoped_stdio_env(env, extra_env);
            stdio_rpc(
                command,
                args,
                &scoped,
                docker_container,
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

/// 在当前上下文中探测指定 MCP Server，返回其暴露的工具目录列表。
pub async fn probe_mcp_server(
    spec: &McpServerSpec,
    extra_env: &BTreeMap<String, String>,
) -> Result<Vec<McpToolSummary>, String> {
    probe_mcp_server_in_context(spec, extra_env, None).await
}

/// 将快照内关联的 MCP Server 桥接为 `ZhuYe` 原生 [`Tool`] 实例集合（连接失败仅记录告警并跳过）。
pub async fn build_tools_for_servers(
    servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
) -> Vec<Arc<dyn Tool>> {
    build_tools_for_servers_in_context(servers, extra_env, None).await
}

/// 在指定容器上下文（可选）中将快照内 MCP Server 桥接为 `ZhuYe` 原生 [`Tool`] 实例集合。
pub async fn build_tools_for_servers_in_context(
    servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
    docker_container: Option<&str>,
) -> Vec<Arc<dyn Tool>> {
    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
    for spec in servers {
        match probe_mcp_server_in_context(spec, extra_env, docker_container).await {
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
                        docker_container: docker_container.map(ToString::to_string),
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

/// 仅保留 MCP Server 自身声明的环境变量（允许空值占位或 `${KEY}` 引用 Run 级 `extra_env`），
/// 避免把无关的 Run 凭据（如 Git Token / 其他模型 Key）或 Worker 宿主机环境泄露给第三方子进程。
fn resolve_scoped_stdio_env(
    server_env: &BTreeMap<String, String>,
    extra_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in server_env {
        let resolved = if v.is_empty() {
            extra_env.get(k).cloned().unwrap_or_default()
        } else if let Some(inner) = v.strip_prefix("${").and_then(|s| s.strip_suffix('}')) {
            extra_env.get(inner).cloned().unwrap_or_else(|| v.clone())
        } else {
            v.clone()
        };
        out.insert(k.clone(), resolved);
    }
    out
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
    docker_container: Option<String>,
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
                let scoped = resolve_scoped_stdio_env(env, &self.extra_env);
                stdio_rpc(
                    command,
                    args,
                    &scoped,
                    self.docker_container.as_deref(),
                    "tools/call",
                    params,
                    timeout,
                )
                .await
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

fn write_temp_env_file(env: &BTreeMap<String, String>) -> Result<TempFileGuard, String> {
    let path = std::env::temp_dir().join(format!("zhuye-mcp-{}.env", uuid::Uuid::new_v4()));
    let mut body = String::new();
    for (k, v) in env {
        if k.contains('=') || k.contains('\n') || v.contains('\n') || v.contains('\r') {
            continue;
        }
        body.push_str(k);
        body.push('=');
        body.push_str(v);
        body.push('\n');
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("创建容器 MCP 临时环境文件失败: {e}"))?;
        f.write_all(body.as_bytes())
            .map_err(|e| format!("写入容器 MCP 临时环境文件失败: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, body.as_bytes())
            .map_err(|e| format!("写入容器 MCP 临时环境文件失败: {e}"))?;
    }
    Ok(TempFileGuard(path))
}

async fn stdio_rpc(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    docker_container: Option<&str>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let mut _env_file_guard: Option<TempFileGuard> = None;
    let mut cmd = if let Some(cname) = docker_container.filter(|s| !s.trim().is_empty()) {
        let mut dc = Command::new("docker");
        dc.arg("exec").arg("-i");
        if !env.is_empty() {
            let guard = write_temp_env_file(env)?;
            dc.arg("--env-file").arg(&guard.0);
            _env_file_guard = Some(guard);
        }
        dc.arg(cname)
            .arg("timeout")
            .arg(timeout.as_secs().max(1).to_string())
            .arg(command)
            .args(args);
        dc
    } else {
        crate::host_exec::ensure_host_exec_allowed(&format!("stdio MCP `{command}`"))?;
        let mut local = Command::new(command);
        local.args(args).env_clear();
        for key in SAFE_BASE_ENV_KEYS {
            if let Ok(val) = std::env::var(key) {
                local.env(key, val);
            }
        }
        local.envs(env);
        local
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 stdio MCP 进程 `{command}` 失败: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("stdio MCP 缺少 stdin")?;
    let stdout = child.stdout.take().ok_or("stdio MCP 缺少 stdout")?;
    let stderr = child.stderr.take();
    // 并发排空 stderr，防止子进程输出超过管道缓冲区（64KB）后永久死锁。
    let stderr_task = stderr.map(|err_pipe| {
        tokio::spawn(async move {
            let _ = crate::host_exec::read_stream_capped(err_pipe, 32 * 1024).await;
        })
    });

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
    tokio::time::timeout(timeout, async {
        stdin
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| format!("写入 stdio MCP 请求失败: {e}"))?;
        let _ = stdin.flush().await;
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| format!("MCP `{method}` 写入请求超时"))??;
    drop(stdin);

    let mut lines = BufReader::new(stdout).lines();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    let outcome = loop {
        tokio::select! {
            _ = &mut deadline => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                break Err(format!("MCP `{method}` 调用超时"));
            }
            res = lines.next_line() => {
                let line = match res {
                    Ok(Some(l)) => l,
                    Ok(None) => break Err("MCP 进程未返回 id=2 响应就提前退出".to_string()),
                    Err(e) => break Err(e.to_string()),
                };
                if let Ok(val) = serde_json::from_str::<Value>(&line)
                    && val.get("id").and_then(|v| v.as_i64()) == Some(2)
                {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    if let Some(err) = val.get("error") {
                        break Err(format!("MCP 返回错误: {err}"));
                    }
                    break Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
    };
    if let Some(t) = stderr_task {
        t.abort();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_scoped_stdio_env_blocks_unrelated_run_secrets() {
        let server_env = BTreeMap::from([
            ("MCP_TOKEN".to_string(), "${MY_SECRET}".to_string()),
            ("EMPTY_REF".to_string(), "".to_string()),
            ("STATIC_OPT".to_string(), "1".to_string()),
        ]);
        let extra = BTreeMap::from([
            ("MY_SECRET".to_string(), "tok-123".to_string()),
            ("EMPTY_REF".to_string(), "resolved".to_string()),
            (
                "OPENAI_API_KEY".to_string(),
                "sk-should-not-leak".to_string(),
            ),
        ]);
        let scoped = resolve_scoped_stdio_env(&server_env, &extra);
        assert_eq!(scoped.get("MCP_TOKEN").map(String::as_str), Some("tok-123"));
        assert_eq!(
            scoped.get("EMPTY_REF").map(String::as_str),
            Some("resolved")
        );
        assert_eq!(scoped.get("STATIC_OPT").map(String::as_str), Some("1"));
        assert!(!scoped.contains_key("OPENAI_API_KEY"));
    }
}
