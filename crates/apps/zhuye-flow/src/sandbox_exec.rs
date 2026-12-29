//! 容器内无 DB / 无主密钥沙箱执行入口（`zhuye-flow sandbox-exec agent | http`）。
//!
//! 从 stdin 读取单次调用 JSON（避免密钥出现在 `ps` argv 或环境变量），
//! `agent` 模式复用 `execute_local_native` 并将事件/门禁/结果以 JSONL 写回 stdout，
//! 并监听 stdin EOF 与 SIGTERM 级联取消容器内任务；
//! `http` 模式在容器网络命名空间内发起受控请求（SSRF 校验 + 禁重定向 + 有界响应体）。

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flow_domain::{
    MAX_OUTBOUND_RESPONSE_BYTES, allow_private_http_from_env, parse_http_url_authority,
    validate_outbound_url, validate_outbound_url_static,
};
use flow_harness::sandbox_agent_exec::{
    SandboxAgentFrame, SandboxAgentRequest, SandboxHttpRequest, SandboxHttpResponse,
};
use flow_harness::zhuye_native::execute_local_native;
use flow_harness::{
    CapabilityRequestSink, GateResultSink, HarnessError, HarnessInvocation, SubflowRequestSink,
};
use flow_protocol::{CapabilityRequestPayload, DynamicSubflowPayload, FlowEvent, GateResult};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

struct StdoutGateSink {
    out: Arc<Mutex<tokio::io::Stdout>>,
}

#[async_trait]
impl GateResultSink for StdoutGateSink {
    async fn submit(&self, result: GateResult) -> Result<(), HarnessError> {
        write_frame(&self.out, &SandboxAgentFrame::Gate { result }).await;
        Ok(())
    }
}

struct StdoutCapabilityRequestSink {
    out: Arc<Mutex<tokio::io::Stdout>>,
}

#[async_trait]
impl CapabilityRequestSink for StdoutCapabilityRequestSink {
    async fn submit(&self, request: CapabilityRequestPayload) -> Result<(), HarnessError> {
        write_frame(&self.out, &SandboxAgentFrame::CapabilityRequest { request }).await;
        Ok(())
    }
}

struct StdoutSubflowRequestSink {
    out: Arc<Mutex<tokio::io::Stdout>>,
}

#[async_trait]
impl SubflowRequestSink for StdoutSubflowRequestSink {
    async fn submit(&self, request: DynamicSubflowPayload) -> Result<(), HarnessError> {
        write_frame(&self.out, &SandboxAgentFrame::SubflowRequest { request }).await;
        Ok(())
    }
}

async fn write_frame(out: &Arc<Mutex<tokio::io::Stdout>>, frame: &SandboxAgentFrame) {
    if let Ok(mut line) = serde_json::to_vec(frame) {
        line.push(b'\n');
        let mut guard = out.lock().await;
        let _ = guard.write_all(&line).await;
        let _ = guard.flush().await;
    }
}

pub async fn run_sandbox_exec(mode: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match mode {
        "agent" => run_agent_mode().await,
        "http" => run_http_mode().await,
        other => Err(format!("不支持的 sandbox-exec 模式: {other}（可选: agent / http）").into()),
    }
}

async fn run_agent_mode() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut stdin_reader = BufReader::new(tokio::io::stdin()).lines();
    let first_line = stdin_reader
        .next_line()
        .await?
        .ok_or("stdin 未收到 SandboxAgentRequest JSON")?;
    let req: SandboxAgentRequest = serde_json::from_str(&first_line)?;

    let cancel = CancellationToken::new();
    // 监听宿主机关闭 stdin 管道或发送取消信号，确保容器内 Agent 在超时/取消后立即停止而非残留僵尸进程。
    let cancel_io = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        #[cfg(unix)]
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        loop {
            #[cfg(unix)]
            tokio::select! {
                line = stdin_reader.next_line() => {
                    match line {
                        Ok(Some(txt)) if txt.trim().is_empty() => continue,
                        _ => {
                            cancel_io.cancel();
                            break;
                        }
                    }
                }
                _ = async {
                    if let Some(ref mut s) = sigterm {
                        let _ = s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    cancel_io.cancel();
                    break;
                }
            }
            #[cfg(not(unix))]
            {
                match stdin_reader.next_line().await {
                    Ok(Some(txt)) if txt.trim().is_empty() => continue,
                    _ => {
                        cancel_io.cancel();
                        break;
                    }
                }
            }
        }
    });

    let out = Arc::new(Mutex::new(tokio::io::stdout()));
    let (tx, mut rx) = mpsc::channel::<FlowEvent>(128);
    let out_ev = out.clone();
    let ev_task = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            write_frame(&out_ev, &SandboxAgentFrame::Event { event }).await;
        }
    });

    let inv = HarnessInvocation {
        run_id: req.run_id,
        node_id: req.node_id,
        prompt: req.prompt,
        workspace_dir: PathBuf::from(req.workspace_dir),
        scratch_dir: PathBuf::from(req.scratch_dir),
        model: req.model,
        effort: req.effort,
        resume_session_id: req.resume_session_id,
        extra_args: req.extra_args,
        role: req.role,
        readonly: req.readonly,
        allowed_tools: req.allowed_tools,
        denied_tools: req.denied_tools,
        enabled_plugins: req.enabled_plugins,
        disabled_plugins: req.disabled_plugins,
        skills: req.skills,
        mcp_servers: req.mcp_servers,
        rules: req.rules,
        toolhub_tools: req.toolhub_tools,
        toolhub_catalog: req.toolhub_catalog,
        allow_dynamic_tool_request: req.allow_dynamic_tool_request,
        allow_dynamic_subflow: req.allow_dynamic_subflow,
        allowed_subflows: req.allowed_subflows,
        artifact_root_dir: req.artifact_root_dir.map(PathBuf::from),
        docker_container: None, // 已位于容器内部，直接本地执行！
        workflow_vars: req.workflow_vars,
        env: req.env,
        gate_sink: Arc::new(StdoutGateSink { out: out.clone() }),
        capability_sink: Some(Arc::new(StdoutCapabilityRequestSink { out: out.clone() })),
        subflow_sink: Some(Arc::new(StdoutSubflowRequestSink { out: out.clone() })),
        event_tx: tx,
        cancel,
    };

    let result = execute_local_native(inv).await;
    cancel_watcher.abort();
    match result {
        Ok(outcome) => {
            let _ = ev_task.await;
            write_frame(&out, &SandboxAgentFrame::Outcome { outcome }).await;
            Ok(())
        }
        Err(err) => {
            let _ = ev_task.await;
            write_frame(
                &out,
                &SandboxAgentFrame::Error {
                    message: err.to_string(),
                },
            )
            .await;
            Err(err.to_string().into())
        }
    }
}

fn has_proxy_env() -> bool {
    ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]
        .iter()
        .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
}

async fn read_body_capped(mut resp: reqwest::Response) -> Result<String, String> {
    let mut buf = Vec::with_capacity(8192);
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        let remain = MAX_OUTBOUND_RESPONSE_BYTES.saturating_sub(buf.len());
        if chunk.len() > remain {
            buf.extend_from_slice(&chunk[..remain]);
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

async fn run_http_mode() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    const MAX_STDIN_BYTES: u64 = 16 * 1024 * 1024;
    let mut raw_buf = Vec::new();
    tokio::io::stdin()
        .take(MAX_STDIN_BYTES + 1)
        .read_to_end(&mut raw_buf)
        .await?;
    if raw_buf.len() as u64 > MAX_STDIN_BYTES {
        return Err("sandbox-exec http stdin 载荷超过 16 MiB 上限".into());
    }
    let raw = String::from_utf8(raw_buf)?;
    let req: SandboxHttpRequest = serde_json::from_str(raw.trim())?;
    let method = reqwest::Method::from_str(&req.method.to_ascii_uppercase())?;
    let allow_private = allow_private_http_from_env();

    let mut client_builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(req.timeout_secs.max(1)))
        .redirect(reqwest::redirect::Policy::none());

    if has_proxy_env() {
        // 经宿主机出口代理出站时容器内可能无外网 DNS，先执行静态 SSRF 校验，DNS/IP 过滤由出口代理强制执行。
        if let Err(err) = validate_outbound_url_static(&req.url, allow_private) {
            let resp_obj = SandboxHttpResponse {
                status_code: 0,
                body: String::new(),
                error: Some(err),
            };
            println!("{}", serde_json::to_string(&resp_obj)?);
            return Ok(());
        }
    } else {
        let url_owned = req.url.clone();
        let pinned = match tokio::task::spawn_blocking(move || {
            validate_outbound_url(&url_owned, allow_private)
        })
        .await
        .map_err(|e| format!("出站校验任务失败: {e}"))?
        {
            Ok(addrs) => addrs,
            Err(err) => {
                let resp_obj = SandboxHttpResponse {
                    status_code: 0,
                    body: String::new(),
                    error: Some(err),
                };
                println!("{}", serde_json::to_string(&resp_obj)?);
                return Ok(());
            }
        };
        if !pinned.is_empty()
            && let Ok((_scheme, host, _port)) = parse_http_url_authority(&req.url)
        {
            client_builder = client_builder.resolve_to_addrs(&host, &pinned);
        }
    }

    let client = client_builder.build()?;
    let mut builder = client.request(method, &req.url);
    for (k, v) in &req.headers {
        builder = builder.header(k, v);
    }
    if let Some(j) = &req.json_body {
        builder = builder.json(j);
    } else if let Some(t) = &req.text_body {
        builder = builder.body(t.clone());
    }
    let resp_obj = match builder.send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            match read_body_capped(resp).await {
                Ok(body) => SandboxHttpResponse {
                    status_code: code,
                    body,
                    error: None,
                },
                Err(e) => SandboxHttpResponse {
                    status_code: code,
                    body: String::new(),
                    error: Some(e),
                },
            }
        }
        Err(e) => SandboxHttpResponse {
            status_code: 0,
            body: String::new(),
            error: Some(e.to_string()),
        },
    };
    let json = serde_json::to_string(&resp_obj)?;
    println!("{json}");
    Ok(())
}
