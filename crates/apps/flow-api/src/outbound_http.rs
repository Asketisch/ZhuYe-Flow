#![deny(warnings)]
//! 控制面出站 HTTP 安全辅助（SSRF 校验、禁重定向绕过、流式响应体上限）。

use std::net::SocketAddr;

use flow_domain::{
    MAX_OUTBOUND_RESPONSE_BYTES, allow_private_http_from_env, parse_http_url_authority,
    validate_outbound_url,
};

/// 异步执行出站 URL SSRF 校验并返回已验证的解析地址列表（供 DNS Pinning 防重绑定）。
pub(crate) async fn validate_outbound_url_pinned(raw_url: &str) -> Result<Vec<SocketAddr>, String> {
    validate_outbound_url_pinned_with_policy(raw_url, allow_private_http_from_env()).await
}

/// 按显式 `allow_private` 策略异步执行出站 URL SSRF 校验与 DNS Pinning。
pub(crate) async fn validate_outbound_url_pinned_with_policy(
    raw_url: &str,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, String> {
    let owned = raw_url.to_string();
    tokio::task::spawn_blocking(move || validate_outbound_url(&owned, allow_private))
        .await
        .map_err(|e| format!("出站校验任务失败: {e}"))?
}

/// 构造禁用自动重定向并钉住已校验 DNS 地址的受控 HTTP 客户端（防 302 跳转与 DNS 重绑定）。
pub(crate) fn safe_http_client_for_url(
    timeout_secs: u64,
    raw_url: &str,
    pinned_addrs: &[SocketAddr],
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none());
    if !pinned_addrs.is_empty()
        && let Ok((_scheme, host, _port)) = parse_http_url_authority(raw_url)
    {
        builder = builder.resolve_to_addrs(&host, pinned_addrs);
    }
    builder
        .build()
        .map_err(|e| format!("构造受控 HTTP 客户端失败: {e}"))
}

/// 构造禁用自动重定向的受控 HTTP 客户端。
#[allow(dead_code)]
pub(crate) fn safe_http_client(timeout_secs: u64) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("safe reqwest client builder must succeed")
}

/// 流式读取 HTTP 响应体并在超出 `max_bytes` 时立即中止，防止超大响应导致内存耗尽。
pub(crate) async fn read_text_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<(String, bool), String> {
    let limit = max_bytes.min(MAX_OUTBOUND_RESPONSE_BYTES);
    let mut buf = Vec::with_capacity(limit.min(8192));
    let mut truncated = false;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取响应流失败: {e}"))?
    {
        let remain = limit.saturating_sub(buf.len());
        if chunk.len() > remain {
            buf.extend_from_slice(&chunk[..remain]);
            truncated = true;
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}
