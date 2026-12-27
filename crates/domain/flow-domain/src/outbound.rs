//! 出站 HTTP URL 安全校验（SSRF 防护）—— 复用 `sandbox_policy::is_blocked_ip`。

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};

use crate::sandbox_policy::is_blocked_ip;

/// 出站 HTTP 响应体默认最大读取字节数（4 MiB），防止超大响应打爆内存。
pub const MAX_OUTBOUND_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// 读取环境变量 `ZHUYE_FLOW_ALLOW_PRIVATE_HTTP` 判断是否显式放行私网/回环 HTTP 出站。
pub fn allow_private_http_from_env() -> bool {
    matches!(
        std::env::var("ZHUYE_FLOW_ALLOW_PRIVATE_HTTP").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("YES")
    )
}

/// 拆分 `scheme://host[:port]/path` 中的 `(scheme, host, port)`，不引入额外 URL 依赖。
pub fn parse_http_url_authority(raw_url: &str) -> Result<(&str, String, u16), String> {
    let trimmed = raw_url.trim();
    let (scheme, rest, default_port) = if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r, 80u16)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r, 443u16)
    } else {
        return Err(format!(
            "出站 URL 仅允许 http:// 或 https:// 协议: `{raw_url}`"
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(format!("出站 URL 缺少主机名: `{raw_url}`"));
    }
    if authority.contains('\\') {
        return Err(format!("出站 URL 主机段不允许包含反斜杠: `{raw_url}`"));
    }
    // 拒绝 userinfo（如 http://user:pass@127.0.0.1），避免混淆目标解析。
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    if authority.contains('@') {
        return Err(format!("出站 URL 不允许内嵌 userinfo: `{raw_url}`"));
    }

    let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return Err(format!("非法 IPv6 主机格式: `{raw_url}`"));
        };
        let port = if let Some(p_str) = tail.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| format!("非法端口号: `{raw_url}`"))?
        } else if tail.is_empty() {
            default_port
        } else {
            return Err(format!("非法主机端口后缀: `{raw_url}`"));
        };
        (ipv6.to_ascii_lowercase(), port)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        if let Ok(port) = p_str.parse::<u16>() {
            (h.to_ascii_lowercase(), port)
        } else {
            return Err(format!("非法端口号: `{raw_url}`"));
        }
    } else {
        (host_port.to_ascii_lowercase(), default_port)
    };

    if host.is_empty() {
        return Err(format!("出站 URL 主机名为空: `{raw_url}`"));
    }
    Ok((scheme, host, port))
}

/// 识别非规范 IPv4 字面量（十进制整数如 `2130706433`、十六进制 `0x7f000001`、八进制前导零 `0177.0.0.1` 等）。
fn is_non_canonical_ipv4_literal(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    let all_numeric_style = parts.iter().all(|p| {
        if p.is_empty() {
            return false;
        }
        if let Some(hex) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
        } else {
            p.bytes().all(|b| b.is_ascii_digit())
        }
    });
    if !all_numeric_style {
        return false;
    }
    // 只有标准十进制四段且无前导零才视为规范 IPv4，其余均视为绕过企图。
    parts.len() != 4
        || parts.iter().any(|p| {
            p.starts_with("0x") || p.starts_with("0X") || (p.len() > 1 && p.starts_with('0'))
        })
}

/// 仅基于语法、保留域名与 IP 字面量执行静态 SSRF 校验（不触发外部 DNS，适用于注册期写前校验）。
pub fn validate_outbound_url_static(raw_url: &str, allow_private: bool) -> Result<(), String> {
    let (_scheme, host, _port) = parse_http_url_authority(raw_url)?;
    let normalized_host = host.trim_end_matches('.');
    if !allow_private && is_non_canonical_ipv4_literal(normalized_host) {
        return Err(format!("出站请求拒绝非规范数字/进制 IPv4 字面量 `{host}`"));
    }
    if !allow_private
        && (normalized_host == "localhost"
            || normalized_host.ends_with(".localhost")
            || normalized_host.ends_with(".local")
            || normalized_host == "metadata.google.internal")
    {
        return Err(format!("出站请求拒绝访问本地或云元数据主机 `{host}`"));
    }
    if let Ok(ip) = normalized_host.parse::<IpAddr>()
        && !allow_private
        && is_blocked_ip(ip)
    {
        return Err(format!("出站请求拒绝访问私网/回环/元数据地址 `{ip}`"));
    }
    Ok(())
}

/// 校验出站 URL 语法、主机名与全部 DNS 解析结果（防私网、回环、链路本地与云元数据 SSRF）。
///
/// 返回通过校验的目标 `SocketAddr` 列表，调用方可在支持时直接钉住解析结果避免 DNS 重绑定。
pub fn validate_outbound_url(
    raw_url: &str,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, String> {
    validate_outbound_url_static(raw_url, allow_private)?;
    let (_scheme, host, port) = parse_http_url_authority(raw_url)?;
    let normalized_host = host.trim_end_matches('.');
    if let Ok(ip) = normalized_host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let addrs: Vec<SocketAddr> = (normalized_host, port)
        .to_socket_addrs()
        .map_err(|e| format!("无法解析出站主机 `{host}:{port}`: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("出站主机 `{host}` 未解析到任何 IP 地址"));
    }
    if !allow_private {
        for addr in &addrs {
            if is_blocked_ip(addr.ip()) {
                return Err(format!(
                    "出站主机 `{host}` 解析到受禁私网/回环/元数据地址 {}",
                    addr.ip()
                ));
            }
        }
    }
    Ok(addrs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_loopback_metadata_and_non_http_schemes() {
        assert!(validate_outbound_url("file:///etc/passwd", false).is_err());
        assert!(validate_outbound_url("http://127.0.0.1:8080/x", false).is_err());
        assert!(validate_outbound_url("http://169.254.169.254/latest/meta-data/", false).is_err());
        assert!(validate_outbound_url("http://localhost:5432/", false).is_err());
        assert!(validate_outbound_url("http://localhost.:5432/", false).is_err());
        assert!(validate_outbound_url("http://metadata.google.internal./", false).is_err());
        assert!(validate_outbound_url("http://[::1]:8090/", false).is_err());
        assert!(validate_outbound_url("http://[::ffff:127.0.0.1]:8080/", false).is_err());
        assert!(validate_outbound_url("http://[::ffff:169.254.169.254]/", false).is_err());
        assert!(validate_outbound_url("http://100.100.100.200/latest/meta-data/", false).is_err());
        assert!(validate_outbound_url("http://0.0.0.1/", false).is_err());
        assert!(validate_outbound_url("http://10.0.0.1/secret", false).is_err());
        assert!(validate_outbound_url("http://user:pass@example.com/", false).is_err());
    }

    #[test]
    fn allows_loopback_when_explicitly_enabled() {
        let addrs = validate_outbound_url("http://127.0.0.1:8080/hook", true).unwrap();
        assert_eq!(addrs, vec!["127.0.0.1:8080".parse().unwrap()]);
    }
}
