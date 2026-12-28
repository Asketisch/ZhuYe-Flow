#![deny(warnings)]
//! 标准输入输出（stdio）MCP 代理桥接命令，将本地 MCP Client 请求转发至远端 `ZhuYe-Flow` `/mcp` 端点。

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// 运行异步 stdio MCP 转发桥接循环（不阻塞 Tokio 调度线程，遵循 JSON-RPC 2.0 通知无回包规范）。
pub async fn run_mcp_stdio_bridge(
    url: String,
    token: String,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let base = url.trim_end_matches('/');
    let endpoint = if base.ends_with("/mcp") {
        base.to_string()
    } else {
        format!("{base}/mcp")
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()?;

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let body: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                write_json_line(&mut out, &err_resp).await?;
                continue;
            }
        };
        let is_notification = body.get("id").is_none();
        let has_request_id = body.get("method").and_then(|v| v.as_str()) == Some("tools/call")
            && body
                .pointer("/params/arguments/request_id")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
        let resp_res =
            send_with_idempotent_retry(&client, &endpoint, &token, &body, has_request_id).await;
        // JSON-RPC 2.0 规范：无 `id` 的 notification 不应向客户端写回响应帧。
        if is_notification {
            continue;
        }
        let resp_json = match resp_res {
            Ok(r) => match r.json::<serde_json::Value>().await {
                Ok(v) => v,
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": body.get("id").cloned().unwrap_or(serde_json::Value::Null),
                    "error": { "code": -32603, "message": format!("Decode error: {err}") }
                }),
            },
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": body.get("id").cloned().unwrap_or(serde_json::Value::Null),
                "error": { "code": -32603, "message": format!("Upstream error: {err}") }
            }),
        };
        write_json_line(&mut out, &resp_json).await?;
    }
    Ok(())
}

/// 当请求显式携带 `request_id` 时，断连/网络错误最多重试 20 秒（依赖服务端幂等回执去重）。
async fn send_with_idempotent_retry(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    body: &serde_json::Value,
    can_retry: bool,
) -> Result<reqwest::Response, reqwest::Error> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut backoff_ms = 250u64;
    loop {
        let mut req = client.post(endpoint).json(body);
        if !token.trim().is_empty() {
            req = req.bearer_auth(token.trim());
        }
        match req.send().await {
            Ok(resp) => return Ok(resp),
            Err(err) if can_retry && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(2000);
                let _ = err;
            }
            Err(err) => return Err(err),
        }
    }
}

async fn write_json_line(
    out: &mut tokio::io::Stdout,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value).unwrap_or_default();
    line.push(b'\n');
    out.write_all(&line).await?;
    out.flush().await
}
