//! 沙箱受控出口白名单代理（HTTP / HTTPS CONNECT），强制执行 `allowed_domains` 并拦截私网与云元数据地址。

use std::net::SocketAddr;
use std::sync::Arc;

use flow_domain::{domain_matches_allowlist, is_blocked_ip};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::sync::oneshot;

/// 代理拦截回调（用于向 `sandbox_events` 或 `run_events` 记录审计告警）。
pub type EgressBlockCallback = Arc<dyn Fn(String, String) + Send + Sync>;

/// 单次运行的受控出口代理实例句柄（Drop 时自动关停监听）。
pub struct EgressProxyHandle {
    pub local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl EgressProxyHandle {
    /// 启动仅监听指定地址的 HTTP CONNECT 出口白名单代理。
    pub async fn start(
        bind_addr: SocketAddr,
        allowed_domains: Vec<String>,
        on_block: Option<EgressBlockCallback>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let (tx, mut rx) = oneshot::channel::<()>();
        let allow = Arc::new(allowed_domains);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _peer)) => {
                                let allow_c = allow.clone();
                                let cb = on_block.clone();
                                tokio::spawn(async move {
                                    let _ = handle_client(stream, &allow_c, cb).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            shutdown_tx: Some(tx),
        })
    }

    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for EgressProxyHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 校验目标 `host:port` 是否命中白名单且全部解析结果不包含私网/回环/元数据 IP。
pub async fn resolve_and_check_target(
    host: &str,
    port: u16,
    allowlist: &[String],
) -> Result<SocketAddr, String> {
    if !domain_matches_allowlist(host, allowlist) {
        return Err(format!("域名 `{host}` 未在 allowed_domains 白名单内"));
    }
    let addrs: Vec<SocketAddr> = lookup_host((host, port))
        .await
        .map_err(|e| format!("DNS 解析 `{host}:{port}` 失败: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("域名 `{host}` 未返回可用地址"));
    }
    for addr in &addrs {
        if is_blocked_ip(addr.ip()) {
            return Err(format!(
                "目标 `{host}` 解析到受禁内网/元数据地址 {}",
                addr.ip()
            ));
        }
    }
    Ok(addrs[0])
}

type ProxyEntry = (String, EgressProxyHandle);

fn proxy_registry() -> &'static std::sync::Mutex<std::collections::HashMap<String, ProxyEntry>> {
    static REG: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, ProxyEntry>>,
    > = std::sync::OnceLock::new();
    REG.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn egress_network_name(container_name: &str) -> String {
    let suffix: String = container_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .rev()
        .take(24)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("zf-eg-{suffix}")
}

/// 为 `allowlist` 网络模式按需创建 `--internal` Docker 网络并启动受控出口代理。
///
/// 若环境禁用代理或宿主机无法绑定网关地址，则返回 `None` 以便调用方 fail-closed 回退至 `--network none`。
pub async fn ensure_egress_network_and_proxy(
    container_name: &str,
    allowed_domains: &[String],
    on_block: Option<EgressBlockCallback>,
) -> Option<(String, String)> {
    if matches!(
        std::env::var("ZHUYE_FLOW_EGRESS_PROXY_ENABLED").as_deref(),
        Ok("0") | Ok("false") | Ok("FALSE")
    ) {
        return None;
    }
    if allowed_domains.is_empty() {
        return None;
    }
    let net_name = egress_network_name(container_name);
    let exists = tokio::process::Command::new("docker")
        .args(["network", "inspect", &net_name])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());
    if !exists {
        let ok = tokio::process::Command::new("docker")
            .args(["network", "create", "--internal", &net_name])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok_and(|s| s.success());
        if !ok {
            tracing::warn!(network = %net_name, "创建 --internal 出口隔离网络失败，回退至 --network none");
            return None;
        }
    }
    let gw_out = tokio::process::Command::new("docker")
        .args([
            "network",
            "inspect",
            &net_name,
            "--format",
            "{{(index .IPAM.Config 0).Gateway}}",
        ])
        .output()
        .await
        .ok()?;
    if !gw_out.status.success() {
        return None;
    }
    let gw_str = String::from_utf8_lossy(&gw_out.stdout).trim().to_string();
    let gw_ip: std::net::IpAddr = gw_str.parse().ok()?;

    let cb = on_block.or_else(|| {
        let cn = container_name.to_string();
        Some(Arc::new(move |host: String, reason: String| {
            tracing::warn!(container = %cn, host = %host, reason = %reason, "沙箱出口代理已拦截请求");
        }))
    });
    let bind = SocketAddr::new(gw_ip, 0);
    let handle = match EgressProxyHandle::start(bind, allowed_domains.to_vec(), cb).await {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!(bind = %bind, error = %e, "绑定受控出口代理失败，回退至 --network none");
            return None;
        }
    };
    let proxy_url = format!("http://{gw_ip}:{}", handle.local_addr.port());
    if let Ok(mut reg) = proxy_registry().lock() {
        reg.insert(container_name.to_string(), (net_name.clone(), handle));
    }
    Some((net_name, proxy_url))
}

/// 查询指定容器的受控出口代理当前是否在本进程存活。
pub fn is_proxy_active(container_name: &str) -> bool {
    proxy_registry()
        .lock()
        .is_ok_and(|reg| reg.contains_key(container_name))
}

/// 停止容器对应的出口代理监听（保留 `--internal` 网络以支持后续重启）。
pub fn stop_egress_proxy(container_name: &str) {
    if let Ok(mut reg) = proxy_registry().lock()
        && let Some((_net, mut handle)) = reg.remove(container_name)
    {
        handle.shutdown();
    }
}

/// 清理容器对应的出口代理并删除其专属 `--internal` Docker 网络。
pub async fn cleanup_egress_for_container(container_name: &str) {
    let net_name = if let Ok(mut reg) = proxy_registry().lock() {
        reg.remove(container_name).map(|(n, mut h)| {
            h.shutdown();
            n
        })
    } else {
        None
    }
    .unwrap_or_else(|| egress_network_name(container_name));
    let _ = tokio::process::Command::new("docker")
        .args(["network", "rm", &net_name])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await;
}

fn is_allowed_egress_port(port: u16) -> bool {
    if let Ok(raw) = std::env::var("ZHUYE_FLOW_EGRESS_ALLOWED_PORTS")
        && !raw.trim().is_empty()
    {
        return raw
            .split(',')
            .filter_map(|p| p.trim().parse::<u16>().ok())
            .any(|p| p == port);
    }
    matches!(port, 80 | 443)
}

async fn handle_client(
    mut client: TcpStream,
    allowlist: &[String],
    on_block: Option<EgressBlockCallback>,
) -> std::io::Result<()> {
    let io_timeout = std::time::Duration::from_secs(15);
    let tunnel_timeout = std::time::Duration::from_secs(300);
    let mut buf = vec![0u8; 8192];
    let n = match tokio::time::timeout(io_timeout, client.read(&mut buf)).await {
        Ok(res) => res?,
        Err(_) => return Ok(()),
    };
    if n == 0 {
        return Ok(());
    }
    let header_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = header_str.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_host_port(target, 443);
        if !is_allowed_egress_port(port) {
            let reason = format!("端口 {port} 不在受控出口允许范围（默认仅 80/443）");
            if let Some(cb) = on_block {
                cb(host.to_string(), reason.clone());
            }
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{reason}",
                reason.len()
            );
            let _ = client.write_all(resp.as_bytes()).await;
            return Ok(());
        }
        match resolve_and_check_target(host, port, allowlist).await {
            Ok(addr) => {
                let mut upstream = match tokio::time::timeout(io_timeout, TcpStream::connect(addr))
                    .await
                {
                    Ok(Ok(s)) => s,
                    _ => {
                        let _ = client
                            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 19\r\n\r\nupstream connect er")
                            .await;
                        return Ok(());
                    }
                };
                client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await?;
                let _ = tokio::time::timeout(
                    tunnel_timeout,
                    tokio::io::copy_bidirectional(&mut client, &mut upstream),
                )
                .await;
            }
            Err(reason) => {
                if let Some(cb) = on_block {
                    cb(host.to_string(), reason.clone());
                }
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{reason}",
                    reason.len()
                );
                let _ = client.write_all(resp.as_bytes()).await;
            }
        }
        return Ok(());
    }

    // 普通 HTTP 代理请求
    let Some(stripped) = target.strip_prefix("http://") else {
        let _ = client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 20\r\n\r\nunsupported protocol")
            .await;
        return Ok(());
    };
    let authority = stripped.split('/').next().unwrap_or_default();
    let (host, port) = split_host_port(authority, 80);
    if !is_allowed_egress_port(port) {
        let reason = format!("端口 {port} 不在受控出口允许范围（默认仅 80/443）");
        if let Some(cb) = on_block {
            cb(host.to_string(), reason.clone());
        }
        let resp = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{reason}",
            reason.len()
        );
        let _ = client.write_all(resp.as_bytes()).await;
        return Ok(());
    }
    match resolve_and_check_target(host, port, allowlist).await {
        Ok(addr) => {
            let mut upstream = match tokio::time::timeout(io_timeout, TcpStream::connect(addr))
                .await
            {
                Ok(Ok(s)) => s,
                _ => {
                    let _ = client
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 19\r\n\r\nupstream connect er")
                        .await;
                    return Ok(());
                }
            };
            upstream.write_all(&buf[..n]).await?;
            let _ = tokio::time::timeout(
                tunnel_timeout,
                tokio::io::copy_bidirectional(&mut client, &mut upstream),
            )
            .await;
        }
        Err(reason) => {
            if let Some(cb) = on_block {
                cb(host.to_string(), reason.clone());
            }
            let resp = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{reason}",
                reason.len()
            );
            let _ = client.write_all(resp.as_bytes()).await;
        }
    }
    Ok(())
}

fn split_host_port(raw: &str, default_port: u16) -> (&str, u16) {
    if let Some((h, p)) = raw.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (h.trim_matches(|c| c == '[' || c == ']'), port);
    }
    (raw.trim_matches(|c| c == '[' || c == ']'), default_port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn egress_proxy_blocks_disallowed_domain() {
        let proxy = EgressProxyHandle::start(
            "127.0.0.1:0".parse().unwrap(),
            vec!["allowed.example".to_string()],
            None,
        )
        .await
        .unwrap();
        let mut s = TcpStream::connect(proxy.local_addr).await.unwrap();
        s.write_all(b"CONNECT blocked.example:443 HTTP/1.1\r\nHost: blocked.example:443\r\n\r\n")
            .await
            .unwrap();
        let mut out = vec![0u8; 512];
        let n = s.read(&mut out).await.unwrap();
        let txt = String::from_utf8_lossy(&out[..n]);
        assert!(txt.contains("403 Forbidden"), "实际响应: {txt}");
    }
}
