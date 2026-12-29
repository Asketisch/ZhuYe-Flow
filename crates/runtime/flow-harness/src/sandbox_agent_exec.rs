//! 容器内 Agent 与受控 HTTP 沙箱执行协议（`flow-sandbox-exec`）。
//!
//! 解决 `ZhuYeNativeHarness` 与 `HttpExecutor` 绕过 Docker 容器边界及 `-e K=V`
//! 明文环境变量泄露的问题：所有配置与一次性凭据经 **stdin JSON** 下发，
//! 事件与结果经 **stdout JSONL** 实时流回 Worker，支持可选 `worker_relay` LLM 中继。

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use flow_domain::preview_truncate::{DEFAULT_COMMAND_PREVIEW_BYTES, truncate_preview_utf8};
use flow_protocol::{
    AgentRoleSpec, CapabilityRequestPayload, DynamicSubflowPayload, FlowEvent, FlowEventCategory,
    GateResult, McpServerSpec, RuleSpec, SkillSpec, TokenUsage, ToolHubCatalogEntry, ToolHubSpec,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;

use crate::{HarnessError, HarnessInvocation, HarnessOutcome};

/// 容器内默认执行器二进制路径（由 `Dockerfile.sandbox` 构建内置）。
pub const DEFAULT_SANDBOX_EXEC_BIN: &str = "/usr/local/bin/flow-sandbox-exec";

/// 返回容器内执行器二进制路径（支持测试环境覆写）。
pub fn sandbox_exec_bin() -> String {
    std::env::var("ZHUYE_FLOW_SANDBOX_EXEC_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SANDBOX_EXEC_BIN.to_string())
}

/// Worker 经 stdin 下发给容器内 `flow-sandbox-exec agent` 的完整调用请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxAgentRequest {
    pub run_id: Uuid,
    pub node_id: String,
    pub prompt: String,
    pub workspace_dir: String,
    pub scratch_dir: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
    pub role: Option<AgentRoleSpec>,
    pub readonly: bool,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub denied_tools: Vec<String>,
    #[serde(default)]
    pub enabled_plugins: Vec<String>,
    #[serde(default)]
    pub disabled_plugins: Vec<String>,
    pub skills: Vec<SkillSpec>,
    pub mcp_servers: Vec<McpServerSpec>,
    pub rules: Vec<RuleSpec>,
    #[serde(default)]
    pub toolhub_tools: Vec<ToolHubSpec>,
    #[serde(default)]
    pub toolhub_catalog: Vec<ToolHubCatalogEntry>,
    #[serde(default)]
    pub allow_dynamic_tool_request: bool,
    #[serde(default)]
    pub allow_dynamic_subflow: bool,
    #[serde(default)]
    pub allowed_subflows: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_root_dir: Option<String>,
    pub workflow_vars: BTreeMap<String, serde_json::Value>,
    pub env: BTreeMap<String, String>,
}

/// 容器内 `flow-sandbox-exec` 发回 Worker 的 JSONL 帧。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SandboxAgentFrame {
    Event { event: FlowEvent },
    Gate { result: GateResult },
    CapabilityRequest { request: CapabilityRequestPayload },
    SubflowRequest { request: DynamicSubflowPayload },
    Outcome { outcome: HarnessOutcome },
    Error { message: String },
}

/// 容器内受控 HTTP 请求描述（经 stdin 传给 `flow-sandbox-exec http`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxHttpRequest {
    pub url: String,
    pub method: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_body: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_body: Option<String>,
    #[serde(default = "default_http_timeout")]
    pub timeout_secs: u64,
}

fn default_http_timeout() -> u64 {
    60
}

/// 容器内受控 HTTP 响应描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxHttpResponse {
    pub status_code: u16,
    pub body: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// 将宿主路径转换为容器 `/workspace/...` 路径（若位于工作区内）。
pub fn map_host_to_container_path(
    host_path: &std::path::Path,
    workspace_dir: &std::path::Path,
) -> String {
    if let Ok(rel) = host_path.strip_prefix(workspace_dir) {
        let s = rel.to_string_lossy().replace('\\', "/");
        if s.is_empty() {
            "/workspace".to_string()
        } else {
            format!("/workspace/{}", s.trim_start_matches('/'))
        }
    } else {
        host_path.to_string_lossy().into_owned()
    }
}

/// 在已启动的 Docker 沙箱容器内运行 `ZhuYeNativeHarness`。
///
/// 严禁在容器缺少执行器时静默回退到宿主机执行，避免破坏隔离红线。
pub async fn execute_native_in_docker(
    inv: HarnessInvocation,
    container_name: &str,
) -> Result<HarnessOutcome, HarnessError> {
    let started = Instant::now();
    let bin = sandbox_exec_bin();
    let container_scratch = map_host_to_container_path(&inv.scratch_dir, &inv.workspace_dir);
    let mut mapped_env = inv.env.clone();
    for forbidden in [
        "DATABASE_URL",
        "ZHUYE_FLOW_MASTER_KEY",
        "ZHUYE_FLOW_JWT_SECRET",
        "ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC",
    ] {
        mapped_env.remove(forbidden);
    }
    for key in ["ZHUYE_FLOW_ROUTE_FILE", "ZHUYE_FLOW_MANAGER_DECISION_FILE"] {
        if let Some(val) = mapped_env.get(key).cloned() {
            let p = std::path::PathBuf::from(&val);
            mapped_env.insert(
                key.to_string(),
                map_host_to_container_path(&p, &inv.workspace_dir),
            );
        }
    }

    let req = SandboxAgentRequest {
        run_id: inv.run_id,
        node_id: inv.node_id.clone(),
        prompt: inv.prompt.clone(),
        workspace_dir: "/workspace".to_string(),
        scratch_dir: container_scratch,
        model: inv.model.clone(),
        effort: inv.effort.clone(),
        resume_session_id: inv.resume_session_id.clone(),
        extra_args: inv.extra_args.clone(),
        role: inv.role.clone(),
        readonly: inv.readonly,
        allowed_tools: inv.allowed_tools.clone(),
        denied_tools: inv.denied_tools.clone(),
        enabled_plugins: inv.enabled_plugins.clone(),
        disabled_plugins: inv.disabled_plugins.clone(),
        skills: inv.skills.clone(),
        mcp_servers: inv.mcp_servers.clone(),
        rules: inv.rules.clone(),
        toolhub_tools: inv.toolhub_tools.clone(),
        toolhub_catalog: inv.toolhub_catalog.clone(),
        allow_dynamic_tool_request: inv.allow_dynamic_tool_request,
        allow_dynamic_subflow: inv.allow_dynamic_subflow,
        allowed_subflows: inv.allowed_subflows.clone(),
        artifact_root_dir: inv
            .artifact_root_dir
            .as_ref()
            .map(|p| map_host_to_container_path(p, &inv.workspace_dir)),
        workflow_vars: inv.workflow_vars.clone(),
        env: mapped_env,
    };

    let mut cmd = Command::new("docker");
    cmd.args([
        "exec",
        "-i",
        "-w",
        "/workspace",
        container_name,
        &bin,
        "agent",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| HarnessError::Init(format!("启动容器执行器 `{bin}` 失败: {e}")))?;

    let mut stdin_guard = child.stdin.take();
    if let Some(ref mut stdin) = stdin_guard {
        let mut line = serde_json::to_vec(&req)
            .map_err(|e| HarnessError::Init(format!("序列化容器调用载荷失败: {e}")))?;
        line.push(b'\n');
        stdin
            .write_all(&line)
            .await
            .map_err(|e| HarnessError::Init(format!("经 stdin 下发容器配置失败: {e}")))?;
        // 仅 flush 保持管道打开：取消时关闭 stdin 即可向容器内 sandbox-exec 传递 EOF 触发优雅取消。
        let _ = stdin.flush().await;
    }

    // 异步实时转发容器 stderr，避免阻塞管道且不丢弃 exit=0 的告警日志。
    let stderr_tx = inv.event_tx.clone();
    let stderr_run = inv.run_id;
    let stderr_node = inv.node_id.clone();
    let stderr_task = child.stderr.take().map(|err_pipe| {
        tokio::spawn(async move {
            let mut reader = BufReader::new(err_pipe).lines();
            let mut buf = String::new();
            while let Ok(Some(line)) = reader.next_line().await {
                let (preview, truncated) =
                    truncate_preview_utf8(&line, DEFAULT_COMMAND_PREVIEW_BYTES);
                if buf.len() < 4096 {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&preview);
                }
                let mut ev = FlowEvent::new(
                    stderr_run,
                    Some(stderr_node.clone()),
                    FlowEventCategory::Log,
                    "sandbox.agent.stderr",
                    serde_json::json!({ "line": preview }),
                );
                ev.stream = Some("stderr".to_string());
                ev.truncated = truncated;
                let _ = stderr_tx.send(ev).await;
            }
            buf
        })
    });

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HarnessError::Init("容器执行器 stdout 管道缺失".to_string()))?;
    let mut reader = BufReader::new(stdout).lines();
    let mut final_outcome: Option<HarnessOutcome> = None;
    let mut exec_error: Option<String> = None;

    loop {
        tokio::select! {
            _ = inv.cancel.cancelled() => {
                // 先关闭 stdin 通知容器内 sandbox-exec 主动触发 CancellationToken，等待短暂宽限再强制结束。
                drop(stdin_guard.take());
                let _ = tokio::time::timeout(Duration::from_millis(400), child.wait()).await;
                let _ = child.kill().await;
                return Err(HarnessError::Cancelled);
            }
            line_res = reader.next_line() => {
                match line_res? {
                    Some(line) => {
                        if let Ok(frame) = serde_json::from_str::<SandboxAgentFrame>(&line) {
                            match frame {
                                SandboxAgentFrame::Event { event } => {
                                    let _ = inv.event_tx.send(event).await;
                                }
                                SandboxAgentFrame::Gate { result } => {
                                    inv.gate_sink.submit(result).await?;
                                }
                                SandboxAgentFrame::CapabilityRequest { request } => {
                                    if let Some(sink) = &inv.capability_sink {
                                        sink.submit(request).await?;
                                    }
                                }
                                SandboxAgentFrame::SubflowRequest { request } => {
                                    if let Some(sink) = &inv.subflow_sink {
                                        sink.submit(request).await?;
                                    }
                                }
                                SandboxAgentFrame::Outcome { outcome } => {
                                    final_outcome = Some(outcome);
                                }
                                SandboxAgentFrame::Error { message } => {
                                    exec_error = Some(message);
                                }
                            }
                        } else if !line.trim().is_empty() {
                            let (preview, truncated) =
                                truncate_preview_utf8(&line, DEFAULT_COMMAND_PREVIEW_BYTES);
                            let mut ev = FlowEvent::new(
                                inv.run_id,
                                Some(inv.node_id.clone()),
                                FlowEventCategory::Log,
                                "sandbox.agent.stdout",
                                serde_json::json!({ "line": preview }),
                            );
                            ev.stream = Some("stdout".to_string());
                            ev.truncated = truncated;
                            let _ = inv.event_tx.send(ev).await;
                        }
                    }
                    None => break,
                }
            }
        }
    }
    drop(stdin_guard.take());

    let status = match tokio::time::timeout(Duration::from_secs(30), child.wait()).await {
        Ok(res) => res?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return Err(HarnessError::Execution(format!(
                "容器内执行器 `{bin}` 退出收尾超时（30s）"
            )));
        }
    };
    let stderr_excerpt = match stderr_task {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };

    if let Some(msg) = exec_error {
        return Err(HarnessError::Execution(msg));
    }
    if !status.success() {
        return Err(HarnessError::Execution(format!(
            "容器内执行器 `{bin}` 退出异常（code={:?}）: {}（请确认镜像已内置 flow-sandbox-exec）",
            status.code(),
            stderr_excerpt.trim()
        )));
    }

    let mut outcome = final_outcome.unwrap_or(HarnessOutcome {
        final_output: String::new(),
        usage: TokenUsage::default(),
        stderr_excerpt: None,
        tool_call_count: 0,
        turn_count: 0,
        duration_ms: started.elapsed().as_millis() as u64,
        session_id: None,
        rollout_uri: None,
    });
    if outcome.stderr_excerpt.is_none() && !stderr_excerpt.is_empty() {
        outcome.stderr_excerpt = Some(stderr_excerpt);
    }
    if outcome.duration_ms == 0 {
        outcome.duration_ms = started.elapsed().as_millis() as u64;
    }
    Ok(outcome)
}

/// 在 Docker 沙箱容器网络命名空间内发起 HTTP 请求（严格受 `--network none` 或出口代理约束）。
pub async fn run_http_in_docker(
    container_name: &str,
    req: &SandboxHttpRequest,
    timeout: Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<SandboxHttpResponse, String> {
    use tokio::io::AsyncReadExt;

    let bin = sandbox_exec_bin();
    let mut cmd = Command::new("docker");
    cmd.args([
        "exec",
        "-i",
        "-w",
        "/workspace",
        container_name,
        &bin,
        "http",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动容器 HTTP 执行器 `{bin}` 失败: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let mut payload =
            serde_json::to_vec(req).map_err(|e| format!("序列化 HTTP 请求失败: {e}"))?;
        payload.push(b'\n');
        stdin
            .write_all(&payload)
            .await
            .map_err(|e| format!("写入容器 HTTP stdin 失败: {e}"))?;
        let _ = stdin.shutdown().await;
    }

    // 修复原因：必须在 child.wait() 之前并发抽干 stdout 与 stderr，否则响应体超过 64 KiB
    // OS 管道缓冲区时会与 child.wait() 相互阻塞导致永久死锁直至超时。
    let max_out = (flow_domain::MAX_OUTBOUND_RESPONSE_BYTES + 128 * 1024) as u64;
    let stdout_task = child.stdout.take().map(|p| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = p.take(max_out).read_to_end(&mut buf).await;
            buf
        })
    });
    let stderr_task = child.stderr.take().map(|p| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = p.take(64 * 1024).read_to_end(&mut buf).await;
            buf
        })
    });

    let wait_res = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            return Err("请求已取消".to_string());
        }
        res = tokio::time::timeout(timeout, child.wait()) => res,
    };

    let status = match wait_res {
        Ok(Ok(st)) => st,
        Ok(Err(e)) => return Err(format!("等待容器 HTTP 退出失败: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            return Err(format!("容器 HTTP 请求超时（{}s）", timeout.as_secs()));
        }
    };

    let out_buf = match stdout_task {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };
    let err_buf = match stderr_task {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    if !status.success() {
        let err_txt = String::from_utf8_lossy(&err_buf);
        return Err(format!(
            "容器 HTTP 执行失败（code={:?}）: {}",
            status.code(),
            err_txt.trim()
        ));
    }

    if out_buf.len() as u64 >= max_out {
        return Err(format!("容器 HTTP 响应超出大小上限（{max_out} 字节）"));
    }
    serde_json::from_slice::<SandboxHttpResponse>(&out_buf).map_err(|e| {
        format!(
            "解析容器 HTTP 响应失败: {e}（原始输出: {}）",
            String::from_utf8_lossy(&out_buf).trim()
        )
    })
}

/// 写入供 `docker exec --env-file` 使用的临时 `0600` 环境文件（避免 `-e K=V` 暴露于宿主机 `ps`）。
pub async fn write_docker_env_file(
    scratch_dir: &std::path::Path,
    system_env: &[(&str, &str)],
    extra_env: &BTreeMap<String, String>,
) -> std::io::Result<std::path::PathBuf> {
    tokio::fs::create_dir_all(scratch_dir).await?;
    let path = scratch_dir.join(format!(".exec_env_{}", Uuid::new_v4().simple()));
    let mut content = String::new();
    let entries = system_env
        .iter()
        .copied()
        .chain(extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    for (k, v) in entries {
        if !v.contains('\n') && !v.contains('\r') {
            content.push_str(&format!("{k}={v}\n"));
        }
    }
    tokio::fs::write(&path, content.as_bytes()).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).await;
    }
    Ok(path)
}
