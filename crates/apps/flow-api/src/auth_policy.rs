#![deny(warnings)]
//! 认证运行策略与轻量滑窗限流（注册开关、开发模式判定、登录/注册防爆破）。

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

use crate::error::ApiError;

/// 判断当前是否显式启用开放注册（`ZHUYE_FLOW_ALLOW_SIGNUP=true`，默认关闭）。
pub fn is_signup_allowed() -> bool {
    matches!(
        std::env::var("ZHUYE_FLOW_ALLOW_SIGNUP").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("YES")
    )
}

/// 进程内滑动窗口限流器（按 IP / 账号键限频）。
struct RateLimiter {
    window: Duration,
    max_hits: usize,
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    fn new(window_secs: u64, max_hits: usize) -> Self {
        Self {
            window: Duration::from_secs(window_secs),
            max_hits,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    fn check_and_record(&self, key: &str) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return true;
        };
        if map.len() > 8192 {
            let w = self.window;
            map.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) <= w));
            if map.len() > 16_384 && !map.contains_key(key) {
                return false;
            }
        }
        let q = map.entry(key.to_string()).or_default();
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) > self.window)
        {
            q.pop_front();
        }
        if q.len() >= self.max_hits {
            return false;
        }
        q.push_back(now);
        true
    }
}

fn login_limiter() -> &'static RateLimiter {
    static L: OnceLock<RateLimiter> = OnceLock::new();
    let max_hits = std::env::var("ZHUYE_FLOW_AUTH_RATE_LIMIT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(20);
    L.get_or_init(|| RateLimiter::new(60, max_hits))
}

fn public_endpoint_limiter() -> &'static RateLimiter {
    static L: OnceLock<RateLimiter> = OnceLock::new();
    L.get_or_init(|| RateLimiter::new(60, 60))
}

fn trust_proxy_headers() -> bool {
    matches!(
        std::env::var("ZHUYE_FLOW_TRUST_PROXY").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE")
    )
}

fn extract_client_key(headers: &HeaderMap, peer: Option<IpAddr>) -> String {
    // 仅在显式配置受信任反向代理时采信 X-Forwarded-For，防止伪造头绕过限流。
    if trust_proxy_headers()
        && let Some(xff) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return xff.to_string();
    }
    peer.map_or_else(|| "direct".to_string(), |ip| ip.to_string())
}

tokio::task_local! {
    /// 由顶层 HTTP 中间件注入当前请求的真实 TCP 对端 IP（避免无代理时全站共享 `"direct"` 限流桶）。
    pub(crate) static CURRENT_PEER_IP: Option<IpAddr>;
}

/// 读取当前异步请求上下文中的对端 IP。
fn current_peer_ip() -> Option<IpAddr> {
    CURRENT_PEER_IP.try_with(|ip| *ip).ok().flatten()
}

/// 将 Axum `ConnectInfo<SocketAddr>` 注入任务局部存储，供限流器与审计共用。
pub(crate) async fn peer_ip_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| ci.0.ip());
    CURRENT_PEER_IP.scope(peer, next.run(req)).await
}

/// 对登录 / 注册 / 刷新接口执行滑窗限流，超限时返回 `429 Too Many Requests`。
pub(crate) fn enforce_auth_rate_limit(
    action: &str,
    headers: &HeaderMap,
    account_hint: Option<&str>,
) -> Result<(), ApiError> {
    let client_ip = extract_client_key(headers, current_peer_ip());
    let ip_key = format!("{action}:ip:{client_ip}");
    if !login_limiter().check_and_record(&ip_key) {
        return Err(ApiError::TooManyRequests(
            "认证请求过于频繁，请稍后再试".to_string(),
        ));
    }
    if let Some(acc) = account_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let acc_key = format!("{action}:acc:{}", acc.to_ascii_lowercase());
        if !login_limiter().check_and_record(&acc_key) {
            return Err(ApiError::TooManyRequests(
                "该账号认证尝试过于频繁，请稍后再试".to_string(),
            ));
        }
    }
    Ok(())
}

/// 对 Webhook 触发与 Runner 注册等公开接口执行滑窗限流。
pub(crate) fn enforce_public_rate_limit(
    action: &str,
    headers: &HeaderMap,
    resource_key: &str,
) -> Result<(), ApiError> {
    let client_ip = extract_client_key(headers, current_peer_ip());
    let key = format!("{action}:{client_ip}:{resource_key}");
    if !public_endpoint_limiter().check_and_record(&key) {
        return Err(ApiError::TooManyRequests(
            "请求过于频繁，请稍后再试".to_string(),
        ));
    }
    Ok(())
}

/// 对高开销写操作（分叉/调试/图补丁/分诊/能力扩展）按用户执行滑窗限流。
pub(crate) fn enforce_user_write_rate_limit(
    action: &str,
    user_id: uuid::Uuid,
) -> Result<(), ApiError> {
    let key = format!("write:{action}:{user_id}");
    if !public_endpoint_limiter().check_and_record(&key) {
        return Err(ApiError::TooManyRequests(
            "写操作过于频繁，请稍后再试".to_string(),
        ));
    }
    Ok(())
}

/// 从 `ApiError` 检查是否需要补充 `TooManyRequests`——若未定义则由 `error.rs` 扩展。
pub(crate) fn parse_allowed_cors_origins() -> Vec<String> {
    std::env::var("ZHUYE_FLOW_CORS_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}
