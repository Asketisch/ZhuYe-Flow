//! Docker 沙箱三层配置合并、配置漂移哈希与安全/配额策略校验。

use std::collections::BTreeSet;

use flow_protocol::{
    SandboxDriftPolicy, SandboxLlmRelayMode, SandboxMode, SandboxNetworkMode, SandboxOverridePatch,
    SandboxPullPolicy, SandboxSpec,
};
use sha2::{Digest, Sha256};

pub use crate::sandbox_validation::{
    domain_matches_allowlist, is_blocked_ip, validate_allowed_domain,
};
use crate::sandbox_validation::{is_root_user_spec, validate_env_key, validate_mount_spec};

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
        let mut by_target: BTreeSet<String> =
            patch.mounts.iter().map(|m| m.target.clone()).collect();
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
        // 工作流显式字段覆盖模板默认值，但不以默认 Ephemeral 误覆盖 Persistent 模板。
        if !workflow.driver.trim().is_empty() {
            out.driver = workflow.driver.clone();
        }
        if workflow.mode != SandboxMode::Ephemeral {
            out.mode = workflow.mode;
        }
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
        if workflow.shm_size_mb.is_some() {
            out.shm_size_mb = workflow.shm_size_mb;
        }
        if workflow.gpu_count.is_some() {
            out.gpu_count = workflow.gpu_count;
        }
        if workflow.exec_timeout_secs.is_some() {
            out.exec_timeout_secs = workflow.exec_timeout_secs;
        }
        if workflow.idle_ttl_secs.is_some() {
            out.idle_ttl_secs = workflow.idle_ttl_secs;
        }
        if workflow.pull_policy != SandboxPullPolicy::IfNotPresent {
            out.pull_policy = workflow.pull_policy;
        }
        if workflow.registry_credential_ref.is_some() {
            out.registry_credential_ref = workflow.registry_credential_ref.clone();
        }
        if workflow.drift_policy != SandboxDriftPolicy::Recreate {
            out.drift_policy = workflow.drift_policy;
        }
        if workflow.llm_relay_mode != SandboxLlmRelayMode::default() {
            out.llm_relay_mode = workflow.llm_relay_mode;
        }
        if !workflow.ports.is_empty() {
            out.ports = workflow.ports.clone();
        }
        if !workflow.dns.is_empty() {
            out.dns = workflow.dns.clone();
        }
        if !workflow.extra_hosts.is_empty() {
            out.extra_hosts = workflow.extra_hosts.clone();
        }
        if !workflow.entrypoint.is_empty() {
            out.entrypoint = workflow.entrypoint.clone();
        }
        if workflow.security != Default::default() {
            out.security = workflow.security.clone();
        }
        for (k, v) in &workflow.labels {
            out.labels.insert(k.clone(), v.clone());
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
        "env_plain": spec.env.plain,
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
    if let Some(cpu_raw) = spec
        .cpu_limit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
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
    if let Some(image) = spec
        .image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && (image.contains('\n') || image.contains('\r') || image.starts_with('-'))
    {
        return Err(format!("非法容器镜像名称: `{image}`"));
    }
    if let Some(wd) = spec
        .working_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
    if !allow_privileged {
        if !spec.security.no_new_privileges {
            return Err("非特权沙箱禁止关闭 no_new_privileges".to_string());
        }
        if let Some(user) = spec.security.user.as_deref()
            && is_root_user_spec(user)
        {
            return Err("非特权沙箱禁止以 root/UID 0 运行容器".to_string());
        }
        if let Some(seccomp) = spec.security.seccomp_profile.as_deref()
            && seccomp.trim().eq_ignore_ascii_case("unconfined")
        {
            return Err("非特权沙箱禁止设置 seccomp_profile=unconfined".to_string());
        }
        if !spec.security.cap_drop.is_empty()
            && !spec
                .security
                .cap_drop
                .iter()
                .any(|c| c.trim().eq_ignore_ascii_case("ALL"))
        {
            return Err("非特权沙箱 cap_drop 必须包含 ALL".to_string());
        }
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
            mounts: vec![flow_protocol::SandboxMountSpec {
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
        assert!(domain_matches_allowlist(
            "api.github.com",
            &spec.allowed_domains
        ));
        assert!(!domain_matches_allowlist("evil.com", &spec.allowed_domains));
    }
}
