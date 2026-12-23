//! Docker 沙箱三层配置合并、配置漂移哈希与安全/配额策略校验。

use std::collections::BTreeSet;
use std::net::IpAddr;

use flow_protocol::{
    SandboxMountSpec, SandboxNetworkMode, SandboxOverridePatch, SandboxSpec,
};
use sha2::{Digest, Sha256};

/// 禁止挂载的宿主机敏感路径前缀（默认安全红线）。
const FORBIDDEN_BIND_PREFIXES: &[&str] = &[
    "/var/run/docker.sock",
    "/run/docker.sock",
    "/proc",
    "/sys",
    "/dev",
    "/etc",
    "/root",
    "/boot",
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

/// 允许非特权沙箱按需声明的 Linux Capabilities 白名单。
const ALLOWED_CAP_ADD: &[&str] = &["CHOWN", "DAC_OVERRIDE", "FOWNER", "SETGID", "SETUID"];

/// 将 [`SandboxOverridePatch`] 按字段合并进基础 [`SandboxSpec`]。
pub fn apply_sandbox_patch(base: &SandboxSpec, patch: &SandboxOverridePatch) -> SandboxSpec {
    let mut out = base.clone();
    if let Some(v) = &patch.profile_ref {
        out.profile_ref = Some(v.clone());
    }
    if let Some(v) = &patch.driver {
        out.driver = v.clone();
    }
    if let Some(v) = &patch.sandbox_ref {
        out.sandbox_ref = Some(v.clone());
    }
    if let Some(v) = &patch.image {
        out.image = Some(v.clone());
    }
    if let Some(v) = &patch.working_dir {
        out.working_dir = Some(v.clone());
    }
    if let Some(v) = patch.network_mode {
        out.network_mode = v;
    }
    if let Some(v) = &patch.allowed_domains {
        out.allowed_domains = v.clone();
    }
    if let Some(v) = patch.isolated_workspace {
        out.isolated_workspace = v;
    }
    if let Some(v) = &patch.init_commands {
        out.init_commands = v.clone();
    }
    if let Some(v) = &patch.cpu_limit {
        out.cpu_limit = Some(v.clone());
    }
    if let Some(v) = patch.memory_mb {
        out.memory_mb = Some(v);
    }
    if let Some(v) = patch.pids_limit {
        out.pids_limit = Some(v);
    }
    if let Some(v) = patch.disk_limit_mb {
        out.disk_limit_mb = Some(v);
    }
    if let Some(v) = patch.shm_size_mb {
        out.shm_size_mb = Some(v);
    }
    if let Some(v) = patch.exec_timeout_secs {
        out.exec_timeout_secs = Some(v);
    }
    if let Some(v) = patch.idle_ttl_secs {
        out.idle_ttl_secs = Some(v);
    }
    if let Some(v) = patch.pull_policy {
        out.pull_policy = v;
    }
    if let Some(v) = patch.drift_policy {
        out.drift_policy = v;
    }
    if let Some(v) = patch.llm_relay_mode {
        out.llm_relay_mode = v;
    }
    if let Some(sec) = &patch.security {
        out.security = sec.clone();
    }
    for (k, v) in &patch.env.plain {
        out.env.plain.insert(k.clone(), v.clone());
    }
    for (k, v) in &patch.env.secret_refs {
        out.env.secret_refs.insert(k.clone(), v.clone());
    }
    if !patch.mounts.is_empty() {
        let mut by_target: BTreeSet<String> = patch.mounts.iter().map(|m| m.target.clone()).collect();
        out.mounts.retain(|m| !by_target.contains(&m.target));
        by_target.clear();
        out.mounts.extend(patch.mounts.iter().cloned());
    }
    for (k, v) in &patch.labels {
        out.labels.insert(k.clone(), v.clone());
    }
    out
}

/// 按 `Profile → 工作流级 → Run 启动覆写 → 节点级覆写` 依次合并出最终沙箱配置。
pub fn resolve_effective_sandbox(
    profile: Option<&SandboxSpec>,
    workflow: &SandboxSpec,
    run_override: Option<&SandboxOverridePatch>,
    node_override: Option<&SandboxOverridePatch>,
) -> SandboxSpec {
    let mut out = profile.cloned().unwrap_or_else(|| workflow.clone());
    if profile.is_some() {
        // 工作流显式字段覆盖模板默认值。
        if !workflow.driver.trim().is_empty() {
            out.driver = workflow.driver.clone();
        }
        out.mode = workflow.mode;
        if workflow.sandbox_ref.is_some() {
            out.sandbox_ref = workflow.sandbox_ref.clone();
        }
        if workflow.image.is_some() {
            out.image = workflow.image.clone();
        }
        if workflow.working_dir.is_some() {
            out.working_dir = workflow.working_dir.clone();
        }
        if !workflow.allowed_domains.is_empty() {
            out.allowed_domains = workflow.allowed_domains.clone();
        }
        if workflow.network_mode != SandboxNetworkMode::None {
            out.network_mode = workflow.network_mode;
        }
        if workflow.isolated_workspace {
            out.isolated_workspace = true;
        }
        if !workflow.init_commands.is_empty() {
            out.init_commands = workflow.init_commands.clone();
        }
        if workflow.cpu_limit.is_some() {
            out.cpu_limit = workflow.cpu_limit.clone();
        }
        if workflow.memory_mb.is_some() {
            out.memory_mb = workflow.memory_mb;
        }
        if workflow.pids_limit.is_some() {
            out.pids_limit = workflow.pids_limit;
        }
        if workflow.disk_limit_mb.is_some() {
            out.disk_limit_mb = workflow.disk_limit_mb;
        }
        for (k, v) in &workflow.env.plain {
            out.env.plain.insert(k.clone(), v.clone());
        }
        for (k, v) in &workflow.env.secret_refs {
            out.env.secret_refs.insert(k.clone(), v.clone());
        }
        if !workflow.mounts.is_empty() {
            out.mounts = workflow.mounts.clone();
        }
    }
    if let Some(patch) = run_override {
        out = apply_sandbox_patch(&out, patch);
    }
    if let Some(patch) = node_override {
        out = apply_sandbox_patch(&out, patch);
    }
    out
}

/// 计算决定容器拓扑与安全边界的稳定 SHA-256 配置哈希（用于漂移检测）。
pub fn compute_sandbox_spec_hash(spec: &SandboxSpec) -> String {
    let normalized = serde_json::json!({
        "driver": spec.driver,
        "image": spec.image,
        "working_dir": spec.working_dir,
        "network_mode": spec.effective_network_mode().as_str(),
        "allowed_domains": spec.allowed_domains,
        "cpu_limit": spec.cpu_limit,
        "memory_mb": spec.memory_mb,
        "pids_limit": spec.pids_limit,
        "shm_size_mb": spec.shm_size_mb,
        "gpu_count": spec.gpu_count,
        "mounts": spec.mounts,
        "ports": spec.ports,
        "dns": spec.dns,
        "extra_hosts": spec.extra_hosts,
        "security": spec.security,
        "entrypoint": spec.entrypoint,
        "env_plain_keys": spec.env.plain.keys().collect::<Vec<_>>(),
        "env_secret_keys": spec.env.secret_refs.keys().collect::<Vec<_>>(),
    });
    let bytes = serde_json::to_vec(&normalized).unwrap_or_default();
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

/// 校验 [`SandboxSpec`] 的参数合法性与基础安全红线。
pub fn validate_sandbox_spec(spec: &SandboxSpec, allow_privileged: bool) -> Result<(), String> {
    if spec.resolved_driver().is_none() {
        return Err(format!(
            "不支持的沙箱驱动 `{}`（可选: auto / os_sandbox / docker / cow / passthrough）",
            spec.driver
        ));
    }
    if let Some(mem) = spec.memory_mb
        && !(64..=1_048_576).contains(&mem)
    {
        return Err("沙箱内存限制 memory_mb 须在 64..=1048576 MB 之间".to_string());
    }
    if let Some(cpu_raw) = spec.cpu_limit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let cpu: f64 = cpu_raw
            .parse()
            .map_err(|_| format!("cpu_limit 格式无效: `{cpu_raw}`"))?;
        if !cpu.is_finite() || !(0.05..=256.0).contains(&cpu) {
            return Err("cpu_limit 须在 0.05..=256.0 核之间".to_string());
        }
    }
    if let Some(pids) = spec.pids_limit
        && !(16..=65_536).contains(&pids)
    {
        return Err("pids_limit 须在 16..=65536 之间".to_string());
    }
    if let Some(disk) = spec.disk_limit_mb
        && !(64..=10_485_760).contains(&disk)
    {
        return Err("disk_limit_mb 须在 64..=10485760 MB 之间".to_string());
    }
    if let Some(image) = spec.image.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && (image.contains('\n') || image.contains('\r') || image.starts_with('-'))
    {
        return Err(format!("非法容器镜像名称: `{image}`"));
    }
    if let Some(wd) = spec.working_dir.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && !wd.starts_with('/')
    {
        return Err(format!("working_dir 必须为容器内绝对路径: `{wd}`"));
    }
    if spec.effective_network_mode() == SandboxNetworkMode::Host && !allow_privileged {
        return Err("host 网络模式需要特权沙箱策略授权".to_string());
    }
    for domain in &spec.allowed_domains {
        validate_allowed_domain(domain)?;
    }
    for mount in &spec.mounts {
        validate_mount_spec(mount, allow_privileged)?;
    }
    for key in spec.env.plain.keys().chain(spec.env.secret_refs.keys()) {
        validate_env_key(key)?;
    }
    for cap in &spec.security.cap_add {
        let upper = cap.trim().to_ascii_uppercase();
        if !allow_privileged && !ALLOWED_CAP_ADD.contains(&upper.as_str()) {
            return Err(format!("Linux Capability `{cap}` 不在非特权白名单内"));
        }
    }
    if !allow_privileged && !spec.security.no_new_privileges {
        return Err("非特权沙箱禁止关闭 no_new_privileges".to_string());
    }
    Ok(())
}

/// 校验节点级或运行级 [`SandboxOverridePatch`]（合并到默认配置后验证）。
pub fn validate_sandbox_override(
    base: &SandboxSpec,
    patch: &SandboxOverridePatch,
    allow_privileged: bool,
) -> Result<(), String> {
    let merged = apply_sandbox_patch(base, patch);
    validate_sandbox_spec(&merged, allow_privileged)
}

/// 校验允许的出口域名（拒绝私网/回环/元数据 IP，防 SSRF 与内网穿透）。
pub fn validate_allowed_domain(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains(' ') {
        return Err(format!("非法的出口域名规则: `{raw}`"));
    }
    let host = trimmed.strip_prefix("*.").unwrap_or(&trimmed);
    if host.is_empty() || host == "localhost" || host.ends_with(".local") {
        return Err(format!("出口白名单禁止本地主机域名: `{raw}`"));
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && is_blocked_ip(ip)
    {
        return Err(format!("出口白名单禁止私网/回环/元数据 IP: `{raw}`"));
    }
    Ok(())
}

/// 判断目标 IP 是否属于禁止代理访问的内网/回环/云元数据地址。
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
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

fn validate_mount_spec(mount: &SandboxMountSpec, allow_privileged: bool) -> Result<(), String> {
    if !mount.target.starts_with('/') || mount.target.contains("..") {
        return Err(format!("挂载目标必须为合法绝对路径: `{}`", mount.target));
    }
    match mount.kind.as_str() {
        "volume" | "cache" => {
            if mount.source.trim().is_empty() || mount.source.contains('/') {
                return Err(format!("命名卷/缓存卷源名称无效: `{}`", mount.source));
            }
        }
        "tmpfs" => {}
        "bind" => {
            if !allow_privileged {
                let src = mount.source.trim();
                if src == "/"
                    || FORBIDDEN_BIND_PREFIXES
                        .iter()
                        .any(|p| src == *p || src.starts_with(&format!("{p}/")))
                {
                    return Err(format!("非特权沙箱禁止绑定挂载敏感宿主机路径: `{src}`"));
                }
            }
        }
        other => {
            return Err(format!("不支持的挂载类型 `{other}`（可选: volume / cache / bind / tmpfs）"));
        }
    }
    Ok(())
}

fn validate_env_key(key: &str) -> Result<(), String> {
    let k = key.trim();
    if k.is_empty()
        || !k
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        || k.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return Err(format!("环境变量键名无效: `{key}`"));
    }
    if FORBIDDEN_ENV_KEYS.contains(&k) {
        return Err(format!("禁止注入受保护的系统/控制面环境变量: `{k}`"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::SandboxMode;

    #[test]
    fn merges_three_tier_sandbox_and_detects_hash_drift() {
        let profile = SandboxSpec {
            mode: SandboxMode::Persistent,
            driver: "docker".into(),
            image: Some("base:1".into()),
            cpu_limit: Some("2.0".into()),
            memory_mb: Some(1024),
            ..Default::default()
        };
        let wf = SandboxSpec {
            memory_mb: Some(2048),
            ..Default::default()
        };
        let node_patch = SandboxOverridePatch {
            image: Some("node:22".into()),
            ..Default::default()
        };
        let effective = resolve_effective_sandbox(Some(&profile), &wf, None, Some(&node_patch));
        assert_eq!(effective.image.as_deref(), Some("node:22"));
        assert_eq!(effective.memory_mb, Some(2048));
        assert_eq!(effective.cpu_limit.as_deref(), Some("2.0"));
        assert_ne!(
            compute_sandbox_spec_hash(&profile),
            compute_sandbox_spec_hash(&effective)
        );
    }

    #[test]
    fn blocks_sensitive_mounts_and_private_ips() {
        let mut spec = SandboxSpec {
            driver: "docker".into(),
            mounts: vec![SandboxMountSpec {
                source: "/var/run/docker.sock".into(),
                target: "/var/run/docker.sock".into(),
                read_only: false,
                kind: "bind".into(),
            }],
            ..Default::default()
        };
        assert!(validate_sandbox_spec(&spec, false).is_err());

        spec.mounts.clear();
        spec.allowed_domains = vec!["169.254.169.254".into()];
        assert!(validate_sandbox_spec(&spec, false).is_err());

        spec.allowed_domains = vec!["*.github.com".into()];
        assert!(validate_sandbox_spec(&spec, false).is_ok());
        assert!(domain_matches_allowlist("api.github.com", &spec.allowed_domains));
        assert!(!domain_matches_allowlist("evil.com", &spec.allowed_domains));
    }
}
