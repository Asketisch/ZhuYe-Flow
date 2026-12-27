#![deny(warnings)]
//! ToolHub `http_template` 运行时：严格模式 Jinja2 渲染 + 域名白名单 + SSRF 拦截。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use flow_domain::{
    MAX_OUTBOUND_RESPONSE_BYTES, allow_private_http_from_env, domain_matches_allowlist,
    parse_http_url_authority, render_str_strict, render_value_strict, validate_outbound_url,
};
use serde_json::{Value, json};

use super::{ToolHubExecContext, ToolHubExecResult};

/// 执行声明式 `HttpTemplate` 工具调用。
#[allow(clippy::too_many_arguments)]
pub async fn execute_http_template(
    method: &str,
    url_template: &str,
    headers_template: &BTreeMap<String, String>,
    body_template: Option<&Value>,
    response_pointer: Option<&str>,
    allowed_domains: &[String],
    required_secrets: &[String],
    timeout: Duration,
    input: &Value,
    ctx: &ToolHubExecContext,
) -> ToolHubExecResult {
    let started = Instant::now();
    let mut env_scope = serde_json::Map::new();
    for sec in required_secrets {
        if let Some(val) = ctx.env.get(sec) {
            env_scope.insert(sec.clone(), json!(val));
        }
    }
    let vars = BTreeMap::from([
        ("input".to_string(), input.clone()),
        ("env".to_string(), Value::Object(env_scope)),
    ]);

    let url = match render_str_strict(url_template, &vars) {
        Ok(u) => u.trim().to_string(),
        Err(e) => {
            return ToolHubExecResult::err(
                format!("HTTP 工具 URL 模板严格渲染失败: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    let allow_private = allow_private_http_from_env();
    let host = match parse_http_url_authority(&url) {
        Ok((_, h, _)) => h,
        Err(e) => {
            return ToolHubExecResult::err(
                format!("HTTP 工具 URL 非法: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };
    if allowed_domains.is_empty() && !allow_private {
        return ToolHubExecResult::err(
            "HTTP 工具未声明 allowed_domains 白名单，默认禁止出站网络访问",
            started.elapsed().as_millis() as u64,
        );
    }
    if !allowed_domains.is_empty() && !domain_matches_allowlist(&host, allowed_domains) {
        return ToolHubExecResult::err(
            format!("目标主机 `{host}` 不在工具声明的 allowed_domains 白名单内"),
            started.elapsed().as_millis() as u64,
        );
    }

    let url_for_dns = url.clone();
    let pinned = match tokio::task::spawn_blocking(move || {
        validate_outbound_url(&url_for_dns, allow_private)
    })
    .await
    {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            return ToolHubExecResult::err(
                format!("HTTP 工具出站安全拦截: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
        Err(e) => {
            return ToolHubExecResult::err(
                format!("HTTP 工具出站校验任务失败: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    let mut headers = BTreeMap::new();
    for (hk, hv) in headers_template {
        match render_str_strict(hv, &vars) {
            Ok(rendered) => {
                headers.insert(hk.clone(), rendered);
            }
            Err(e) => {
                return ToolHubExecResult::err(
                    format!("HTTP 请求头 `{hk}` 模板渲染失败: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
        }
    }

    let body = match body_template {
        Some(tpl) => match render_value_strict(tpl, &vars) {
            Ok(v) => Some(v),
            Err(e) => {
                return ToolHubExecResult::err(
                    format!("HTTP 请求体模板渲染失败: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
        },
        None => None,
    };

    let parsed_method =
        match reqwest::Method::from_bytes(method.trim().to_ascii_uppercase().as_bytes()) {
            Ok(m) => m,
            Err(e) => {
                return ToolHubExecResult::err(
                    format!("非法 HTTP 方法 `{method}`: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
        };

    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if !pinned.is_empty() {
        builder = builder.resolve_to_addrs(&host, &pinned);
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(e) => {
            return ToolHubExecResult::err(
                format!("构建 HTTP 客户端失败: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    let mut req = client.request(parsed_method, &url);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    if let Some(b) = body {
        req = req.json(&b);
    }

    let mut resp = tokio::select! {
        _ = ctx.cancel.cancelled() => {
            return ToolHubExecResult::err("HTTP 工具执行被取消", started.elapsed().as_millis() as u64);
        }
        r = req.send() => match r {
            Ok(resp) => resp,
            Err(e) => {
                return ToolHubExecResult::err(
                    format!("HTTP 请求失败: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
        }
    };

    let status = resp.status();
    let mut buf = Vec::with_capacity(8192);
    loop {
        tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return ToolHubExecResult::err("读取 HTTP 响应体时被取消", started.elapsed().as_millis() as u64);
            }
            chunk_res = resp.chunk() => match chunk_res {
                Ok(Some(chunk)) => {
                    let remain = MAX_OUTBOUND_RESPONSE_BYTES.saturating_sub(buf.len());
                    if chunk.len() > remain {
                        buf.extend_from_slice(&chunk[..remain]);
                        break;
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    return ToolHubExecResult::err(
                        format!("读取 HTTP 响应体失败: {e}"),
                        started.elapsed().as_millis() as u64,
                    );
                }
            }
        }
    }
    let secret_vals: Vec<&str> = required_secrets
        .iter()
        .filter_map(|s| ctx.env.get(s).map(String::as_str))
        .collect();
    let raw_text = flow_domain::redact_with_values(&String::from_utf8_lossy(&buf), &secret_vals);
    let elapsed = started.elapsed().as_millis() as u64;

    if !status.is_success() {
        return ToolHubExecResult::err(
            format!("HTTP 状态码非 2xx（{}）: {}", status.as_u16(), raw_text),
            elapsed,
        );
    }

    let mut parsed = serde_json::from_str::<Value>(raw_text.trim()).ok();
    if let Some(ptr) = response_pointer.map(str::trim).filter(|s| !s.is_empty())
        && let Some(ref val) = parsed
    {
        if let Some(extracted) = val.pointer(ptr).cloned() {
            let text =
                serde_json::to_string_pretty(&extracted).unwrap_or_else(|_| raw_text.clone());
            return ToolHubExecResult {
                ok: true,
                output_text: text,
                output_json: Some(extracted),
                stderr: None,
                duration_ms: elapsed,
                error: None,
            };
        }
        return ToolHubExecResult::err(format!("HTTP 响应 JSON 未命中指针 `{ptr}`"), elapsed);
    }
    if parsed.is_none() {
        parsed = Some(json!({ "status": status.as_u16(), "body": raw_text }));
    }
    ToolHubExecResult {
        ok: true,
        output_text: raw_text,
        output_json: parsed,
        stderr: None,
        duration_ms: elapsed,
        error: None,
    }
}
