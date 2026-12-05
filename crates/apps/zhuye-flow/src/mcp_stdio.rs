#![deny(warnings)]
//! 标准输入输出（stdio）MCP 代理桥接命令，将本地 MCP Client 请求转发至远端 `ZhuYe-Flow` `/mcp` 端点。

use std::io::{BufRead, Write};

use serde_json::json;

/// 运行 stdio MCP 转发桥接循环。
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

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    for line_res in stdin.lock().lines() {
        let line = line_res?;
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
                writeln!(out, "{err_resp}")?;
                out.flush()?;
                continue;
            }
        };
        let mut req = client.post(&endpoint).json(&body);
        if !token.trim().is_empty() {
            req = req.bearer_auth(token.trim());
        }
        let resp_json = match req.send().await {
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
        writeln!(out, "{resp_json}")?;
        out.flush()?;
    }
    Ok(())
}
