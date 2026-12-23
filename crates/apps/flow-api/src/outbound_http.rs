#![deny(warnings)]
//! 控制面出站 HTTP 安全辅助（SSRF 校验、禁重定向绕过、流式响应体上限）。

use flow_domain::{
    MAX_OUTBOUND_RESPONSE_BYTES, allow_private_http_from_env, validate_outbound_url,
};

/// 异步执行出站 URL SSRF 校验（DNS 解析放入阻塞线程池，避免卡住 Tokio 工作线程）。
pub(crate) async fn validate_outbound_url_async(raw_url: &str) -> Result<(), String> {
    let owned = raw_url.to_string();
    let allow_private = allow_private_http_from_env();
    tokio::task::spawn_blocking(move || validate_outbound_url(&owned, allow_private))
        .await
        .map_err(|e| format!("出站校验任务失败: {e}"))?
        .map(|_| ())
}

/// 构造禁用自动重定向的受控 HTTP 客户端（防止 302 跳转至内网/元数据地址绕过 SSRF 检查）。
pub(crate) fn safe_http_client(timeout_secs: u64) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default()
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
