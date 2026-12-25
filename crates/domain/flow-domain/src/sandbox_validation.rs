//! Docker 沙箱网络地址、挂载路径与环境变量安全校验子模块。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path};

use flow_protocol::SandboxMountSpec;

/// 禁止非特权沙箱绑定挂载的宿主机敏感路径前缀（已做词法规范化后再比对）。
const FORBIDDEN_BIND_PREFIXES: &[&str] = &[
    "/var", "/run", "/home", "/tmp", "/proc", "/sys", "/dev", "/etc", "/root", "/boot",
];

/// 禁止被 `env.plain` 或 `env.secret_refs` 直接覆写的危险变量键名。
const FORBIDDEN_ENV_KEYS: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "ZHUYE_FLOW_MASTER_KEY",
    "ZHUYE_FLOW_JWT_SECRET",
    "DATABASE_URL",
];

/// 校验允许的出口域名（拒绝私网/回环/元数据 IP，防 SSRF 与内网穿透）。
pub fn validate_allowed_domain(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains(' ') {
        return Err(format!("非法的出口域名规则: `{raw}`"));
    }
    let host = trimmed.strip_prefix("*.").unwrap_or(&trimmed);
    let clean_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if clean_host.is_empty()
        || clean_host == "localhost"
        || clean_host.ends_with(".localhost")
        || clean_host.ends_with(".local")
        || clean_host == "metadata.google.internal"
    {
        return Err(format!("出口白名单禁止本地或云元数据域名: `{raw}`"));
    }
    if let Ok(ip) = clean_host.parse::<IpAddr>()
        && is_blocked_ip(ip)
    {
        return Err(format!("出口白名单禁止私网/回环/元数据 IP: `{raw}`"));
    }
    Ok(())
}

/// 判断 IPv4 地址是否属于受禁地址段（回环/私网/链路本地/CGNAT 阿里云元数据/保留/广播）。
fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    let is_this_network = octets[0] == 0;
    let is_benchmark = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
    let is_reserved = octets[0] >= 240;
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_multicast()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || is_cgnat
        || is_this_network
        || is_benchmark
        || is_reserved
}

/// 判断 IPv6 地址是否属于受禁地址段（含 IPv4-mapped、IPv4-compatible、NAT64 与 6to4 绕过防护）。
fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || v6.is_unique_local()
        || v6.is_unicast_link_local()
    {
        return true;
    }
    // 修复原因：Rust 标准库对 `::ffff:127.0.0.1` / `::ffff:169.254.169.254` 等映射地址
    // 不会命中上述 IPv6 判定，必须解包回 IPv4 复用同一受禁规则。
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_blocked_ipv4(mapped);
    }
    #[allow(deprecated)]
    if let Some(compat) = v6.to_ipv4() {
        return is_blocked_ipv4(compat);
    }
    let segs = v6.segments();
    // NAT64 well-known prefix 64:ff9b::/96 与 local-use 64:ff9b:1::/48
    if segs[0] == 0x0064 && segs[1] == 0xff9b {
        let embedded = Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        );
        return is_blocked_ipv4(embedded);
    }
    // 6to4 prefix 2002::/16 内嵌 IPv4
    if segs[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (segs[1] >> 8) as u8,
            (segs[1] & 0xff) as u8,
            (segs[2] >> 8) as u8,
            (segs[2] & 0xff) as u8,
        );
        return is_blocked_ipv4(embedded);
    }
    // Teredo 2001:0000::/32 与废弃站点本地 fec0::/10
    (segs[0] == 0x2001 && segs[1] == 0x0000) || (segs[0] & 0xffc0) == 0xfec0
}

/// 判断目标 IP 是否属于禁止代理访问的内网/回环/云元数据地址。
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

/// 判断目标主机名是否命中 `allowed_domains` 规则列表（支持精确与 `*.` 通配）。
pub fn domain_matches_allowlist(host: &str, allowlist: &[String]) -> bool {
    let target = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if target.is_empty() {
        return false;
    }
    allowlist.iter().any(|rule| {
        let r = rule.trim().trim_end_matches('.').to_ascii_lowercase();
        if let Some(suffix) = r.strip_prefix("*.") {
            target == suffix || target.ends_with(&format!(".{suffix}"))
        } else {
            target == r
        }
    })
}

/// 将绝对路径做词法规范化（拒绝含 `..`、空字节或逗号，消除重复 `/` 与 `.`）。
fn normalize_abs_posix_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed.starts_with('/')
        || trimmed.contains('\0')
        || trimmed.contains(',')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
        return Err(format!("挂载路径格式非法: `{raw}`"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::RootDir => {}
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => {
                return Err(format!("挂载路径禁止包含父目录穿越: `{raw}`"));
            }
            Component::Normal(seg) => {
                let s = seg
                    .to_str()
                    .ok_or_else(|| format!("挂载路径含非 UTF-8 字符: `{raw}`"))?;
                parts.push(s);
            }
        }
    }
    if parts.is_empty() {
        Ok("/".to_string())
    } else {
        Ok(format!("/{}", parts.join("/")))
    }
}

/// 校验单个沙箱挂载配置（防止选项注入、路径穿越与非特权敏感目录绑定）。
pub(crate) fn validate_mount_spec(
    mount: &SandboxMountSpec,
    allow_privileged: bool,
) -> Result<(), String> {
    let _norm_target = normalize_abs_posix_path(&mount.target).map_err(|_| {
        format!(
            "挂载目标必须为合法绝对路径且不含穿越/逗号: `{}`",
            mount.target
        )
    })?;
    match mount.kind.as_str() {
        "volume" | "cache" => {
            let src = mount.source.trim();
            if src.is_empty()
                || src.contains('/')
                || src.contains(',')
                || src.contains("..")
                || src.starts_with('-')
            {
                return Err(format!("命名卷/缓存卷源名称无效: `{}`", mount.source));
            }
        }
        "tmpfs" => {}
        "bind" => {
            let norm_src = normalize_abs_posix_path(&mount.source)?;
            if !allow_privileged
                && (norm_src == "/"
                    || FORBIDDEN_BIND_PREFIXES
                        .iter()
                        .any(|p| norm_src == *p || norm_src.starts_with(&format!("{p}/"))))
            {
                return Err(format!(
                    "非特权沙箱禁止绑定挂载敏感宿主机路径: `{}`",
                    mount.source
                ));
            }
        }
        other => {
            return Err(format!(
                "不支持的挂载类型 `{other}`（可选: volume / cache / bind / tmpfs）"
            ));
        }
    }
    Ok(())
}

/// 校验沙箱环境变量键名，阻断注入敏感控制面与动态链接器劫持变量。
pub(crate) fn validate_env_key(key: &str) -> Result<(), String> {
    let k = key.trim();
    if k.is_empty()
        || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || k.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return Err(format!("环境变量键名无效: `{key}`"));
    }
    if FORBIDDEN_ENV_KEYS.contains(&k) {
        return Err(format!("禁止注入受保护的系统/控制面环境变量: `{k}`"));
    }
    Ok(())
}

/// 校验容器运行用户字符串在非特权模式下不得提权为 `root` / `0`。
pub(crate) fn is_root_user_spec(user: &str) -> bool {
    let trimmed = user.trim().to_ascii_lowercase();
    let uid_part = trimmed.split(':').next().unwrap_or("").trim();
    uid_part == "0" || uid_part == "root"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ipv4_mapped_ipv6_cgnat_and_bind_mount_bypass() {
        assert!(is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("100.100.100.200".parse().unwrap()));
        assert!(is_blocked_ip("0.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("64:ff9b::127.0.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));

        for bad_src in [
            "/var",
            "/run",
            "/home/user",
            "//etc",
            "/tmp/../var/run/docker.sock",
            "/opt/data,readonly=false",
        ] {
            let m = SandboxMountSpec {
                source: bad_src.into(),
                target: "/mnt/x".into(),
                read_only: true,
                kind: "bind".into(),
            };
            assert!(
                validate_mount_spec(&m, false).is_err(),
                "应拒绝绑定路径: {bad_src}"
            );
        }
    }
}
