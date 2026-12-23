//! 容器内无 DB / 无主密钥沙箱执行入口（`zhuye-flow sandbox-exec agent | http`）。
//!
//! 从 stdin 读取单次调用 JSON（避免密钥出现在 `ps` argv 或环境变量），
//! `agent` 模式复用 `execute_local_native` 并将事件/门禁/结果以 JSONL 写回 stdout；
//! `http` 模式在容器网络命名空间内发起请求并输出 JSON 响应。

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flow_harness::sandbox_agent_exec::{
    SandboxAgentFrame, SandboxAgentRequest, SandboxHttpRequest, SandboxHttpResponse,
};
use flow_harness::zhuye_native::execute_local_native;
use flow_harness::{GateResultSink, HarnessError, HarnessInvocation};
use flow_protocol::{FlowEvent, GateResult};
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
        role: req.role,
        readonly: req.readonly,
        skills: req.skills,
        mcp_servers: req.mcp_servers,
        rules: req.rules,
        docker_container: None, // 已位于容器内部，直接本地执行！
        workflow_vars: req.workflow_vars,
        env: req.env,
        gate_sink: Arc::new(StdoutGateSink { out: out.clone() }),
        event_tx: tx,
        cancel: CancellationToken::new(),
    };

    match execute_local_native(inv).await {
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

async fn run_http_mode() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut raw = String::new();
    tokio::io::stdin().read_to_string(&mut raw).await?;
    let req: SandboxHttpRequest = serde_json::from_str(raw.trim())?;
    let method = reqwest::Method::from_str(&req.method.to_ascii_uppercase())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(req.timeout_secs.max(1)))
        .build()?;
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
            match resp.text().await {
                Ok(body) => SandboxHttpResponse {
                    status_code: code,
                    body,
                    error: None,
                },
                Err(e) => SandboxHttpResponse {
                    status_code: code,
                    body: String::new(),
                    error: Some(e.to_string()),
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
