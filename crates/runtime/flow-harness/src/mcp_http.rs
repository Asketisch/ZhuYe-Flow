//! Streamable HTTP MCP 客户端传输实现（SSRF 防护、DNS 绑定、有界读取与 Session 握手）。

use std::collections::BTreeMap;
use std::time::Duration;

use flow_domain::{
    allow_private_http_from_env, parse_http_url_authority, validate_outbound_url,
    validate_outbound_url_static,
};
use serde_json::{Value, json};

/// HTTP MCP 响应体读取硬上限（4 MiB），防止恶意或异常远端打爆内存。
const MAX_MCP_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

fn has_proxy_env() -> bool {
    ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]
        .iter()
        .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
}

async fn build_safe_mcp_http_client(
    url: &str,
    timeout: Duration,
) -> Result<reqwest::Client, String> {
    let allow_private = allow_private_http_from_env();
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if has_proxy_env() {
        // 容器内经由宿主机出站代理访问外部网络时本地无外网 DNS，仅执行静态 SSRF 规则校验；
        // 实际目标域名与 IP 阻断由宿主机代理统一强制执行。
        validate_outbound_url_static(url, allow_private)
            .map_err(|e| format!("HTTP MCP 出站目标被拒绝: {e}"))?;
    } else {
        let url_owned = url.to_string();
        let addrs =
            tokio::task::spawn_blocking(move || validate_outbound_url(&url_owned, allow_private))
                .await
                .map_err(|e| format!("HTTP MCP 出站校验任务异常: {e}"))?
                .map_err(|e| format!("HTTP MCP 出站目标被拒绝: {e}"))?;
        let (_scheme, host, _port) =
            parse_http_url_authority(url).map_err(|e| format!("HTTP MCP URL 解析失败: {e}"))?;
        if !addrs.is_empty() {
            builder = builder.resolve_to_addrs(&host, &addrs);
        }
    }
    builder.build().map_err(|e| e.to_string())
}

async fn read_bounded_body(mut resp: reqwest::Response) -> Result<String, String> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if buf.len().saturating_add(chunk.len()) > MAX_MCP_HTTP_BODY_BYTES {
            return Err(format!(
                "HTTP MCP 响应体积超过上限（{} 字节）",
                MAX_MCP_HTTP_BODY_BYTES
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_mcp_json_or_sse(raw: &str) -> Result<Value, String> {
    serde_json::from_str(raw.trim())
        .or_else(|_| {
            raw.lines()
                .filter_map(|l| l.strip_prefix("data:"))
                .find_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
                .ok_or_else(|| serde_json::Error::io(std::io::Error::other("无效 JSON/SSE")))
        })
        .map_err(|e| format!("解析 HTTP MCP 响应失败: {e}"))
}

/// 发起 Streamable HTTP MCP JSON-RPC 2.0 调用（带 initialize / Mcp-Session-Id 握手与 SSRF 校验）。
pub(crate) async fn http_rpc(
    url: &str,
    headers: &BTreeMap<String, String>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let client = build_safe_mcp_http_client(url, timeout).await?;

    // Streamable HTTP 规范握手：先发送 initialize 捕获可选 Mcp-Session-Id，
    // 若对端为无状态简易实现则平滑降级直接发起目标方法请求。
    let mut session_id: Option<String> = None;
    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "zhuye-flow", "version": "0.1.0" }
        }
    });
    let mut init_req = client
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&init_body);
    for (k, v) in headers {
        init_req = init_req.header(k, v);
    }
    if let Ok(init_resp) = init_req.send().await
        && init_resp.status().is_success()
    {
        if let Some(sid) = init_resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            session_id = Some(sid.to_string());
        }
        let _ = read_bounded_body(init_resp).await;
        let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let mut n_req = client
            .post(url)
            .header("Accept", "application/json, text/event-stream")
            .json(&notif);
        if let Some(ref sid) = session_id {
            n_req = n_req.header("Mcp-Session-Id", sid);
        }
        for (k, v) in headers {
            n_req = n_req.header(k, v);
        }
        let _ = n_req.send().await;
    }

    let body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params
    });
    let mut req = client
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&body);
    if let Some(ref sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求 HTTP MCP `{url}` 失败: {e}"))?;
    let status = resp.status();
    let raw = read_bounded_body(resp).await?;
    if !status.is_success() {
        return Err(format!("HTTP MCP 返回状态码 {status}: {raw}"));
    }
    let val = parse_mcp_json_or_sse(&raw)?;
    if let Some(err) = val.get("error") {
        return Err(format!("HTTP MCP 返回错误: {err}"));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn http_mcp_blocks_loopback_and_metadata_ssrf() {
        let err = http_rpc(
            "http://169.254.169.254/latest/meta-data/",
            &BTreeMap::new(),
            "tools/list",
            json!({}),
            Duration::from_secs(3),
        )
        .await
        .unwrap_err();
        assert!(err.contains("出站目标被拒绝"), "unexpected err: {err}");
    }
}
