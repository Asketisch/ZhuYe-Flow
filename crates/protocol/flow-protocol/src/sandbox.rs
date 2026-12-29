//! 双模式沙箱环境契约（常驻沙盒 `persistent` 与即用即销毁沙盒 `ephemeral`）。

use serde::{Deserialize, Serialize};

/// 沙箱生命周期模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    /// 即用即销毁沙盒：每次 Run 独立创建隔离环境，Run 终态后自动销毁回收。
    #[default]
    Ephemeral,
    /// 常驻沙盒：跨多次 Run 持久化保留工作区、依赖缓存与容器状态。
    Persistent,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ephemeral => "ephemeral",
            Self::Persistent => "persistent",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ephemeral" => Some(Self::Ephemeral),
            "persistent" => Some(Self::Persistent),
            _ => None,
        }
    }
}

/// 沙箱隔离驱动类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxDriver {
    /// 自动选择当前宿主环境最优可用驱动（OS 沙箱或 Docker 容器）。
    #[default]
    Auto,
    /// OS 内核级沙箱（macOS Seatbelt / Linux Landlock）。
    OsSandbox,
    /// Docker 容器级隔离沙盒（独立容器文件系统与进程/网络隔离）。
    Docker,
    /// gVisor (`runsc`) 用户态内核容器沙盒（支持内存级 Checkpoint/Restore 与四级快照）。
    Gvisor,
    /// 写时复制隔离工作区 + OS 沙箱。
    Cow,
    /// 直通工作区（仅目录隔离，不启用 OS/容器强约束）。
    Passthrough,
}

impl SandboxDriver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::OsSandbox => "os_sandbox",
            Self::Docker => "docker",
            Self::Gvisor => "gvisor",
            Self::Cow => "cow",
            Self::Passthrough => "passthrough",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "os_sandbox" => Some(Self::OsSandbox),
            "docker" => Some(Self::Docker),
            "gvisor" => Some(Self::Gvisor),
            "cow" => Some(Self::Cow),
            "passthrough" => Some(Self::Passthrough),
            _ => None,
        }
    }
}

/// 沙箱四级生命周期层级（参考 Sandstorm 极限快照分层设计）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxTier {
    /// 热态：进程运行中，随时响应执行。
    #[default]
    Hot,
    /// 冻结态：进程已 cgroup.freeze / docker pause，内存可被回收但毫秒级解冻。
    Frozen,
    /// 快照态：内存状态（gVisor）或容器文件系统温层（Docker）已落盘，零常驻内存。
    Snapshot,
    /// 分离态：仅保留工作区卷与元数据，容器已销毁。
    Detached,
}

impl SandboxTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hot => "hot",
            Self::Frozen => "frozen",
            Self::Snapshot => "snapshot",
            Self::Detached => "detached",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hot" => Some(Self::Hot),
            "frozen" => Some(Self::Frozen),
            "snapshot" | "snapshotted" => Some(Self::Snapshot),
            "detached" => Some(Self::Detached),
            _ => None,
        }
    }
}

/// 快照底层实现类型（诚实标注是否含完整进程内存）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxSnapshotKind {
    /// gVisor (`runsc`) 进程内存级 Checkpoint/Restore 快照。
    GvisorMemCheckpoint,
    /// 无 `runsc` 时透明降级的 Docker 温层 commit 快照（不保留内存进程）。
    DockerWarmCommit,
}

impl SandboxSnapshotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GvisorMemCheckpoint => "gvisor_mem_checkpoint",
            Self::DockerWarmCommit => "docker_warm_commit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gvisor_mem_checkpoint" => Some(Self::GvisorMemCheckpoint),
            "docker_warm_commit" => Some(Self::DockerWarmCommit),
            _ => None,
        }
    }
}

/// 沙箱空闲自动分级降级策略（单位：秒）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxIdleTierPolicy {
    #[serde(default = "default_true_flag")]
    pub auto_tiering_enabled: bool,
    #[serde(default = "default_hot_to_frozen_secs")]
    pub hot_to_frozen_secs: u64,
    #[serde(default = "default_frozen_to_snapshot_secs")]
    pub frozen_to_snapshot_secs: u64,
    #[serde(default = "default_snapshot_to_detached_secs")]
    pub snapshot_to_detached_secs: u64,
    #[serde(default = "default_true_flag")]
    pub enable_hot_reclaim: bool,
}

fn default_true_flag() -> bool {
    true
}
fn default_hot_to_frozen_secs() -> u64 {
    60
}
fn default_frozen_to_snapshot_secs() -> u64 {
    300
}
fn default_snapshot_to_detached_secs() -> u64 {
    3600
}

impl Default for SandboxIdleTierPolicy {
    fn default() -> Self {
        Self {
            auto_tiering_enabled: true,
            hot_to_frozen_secs: default_hot_to_frozen_secs(),
            frozen_to_snapshot_secs: default_frozen_to_snapshot_secs(),
            snapshot_to_detached_secs: default_snapshot_to_detached_secs(),
            enable_hot_reclaim: true,
        }
    }
}

/// Worker 内存余量与沙箱分层统计快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkerHeadroomSnapshot {
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub used_ratio: f64,
    pub psi_mem_some_avg10: f64,
    pub psi_mem_full_avg10: f64,
    pub zswap_available: bool,
    pub runsc_available: bool,
    pub hot_count: u64,
    pub frozen_count: u64,
    pub snapshot_count: u64,
    pub detached_count: u64,
}

/// 沙箱实例运行时状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxStatus {
    #[default]
    Provisioning,
    Ready,
    Busy,
    Paused,
    Frozen,
    Snapshotted,
    Detached,
    Stopped,
    StopRequested,
    PauseRequested,
    UnpauseRequested,
    FreezeRequested,
    SnapshotRequested,
    WakeRequested,
    DetachRequested,
    RestartRequested,
    ResetRequested,
    RecreateRequested,
    DestroyRequested,
    Destroyed,
    Error,
}

impl SandboxStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Provisioning => "provisioning",
            Self::Ready => "ready",
            Self::Busy => "busy",
            Self::Paused => "paused",
            Self::Frozen => "frozen",
            Self::Snapshotted => "snapshotted",
            Self::Detached => "detached",
            Self::Stopped => "stopped",
            Self::StopRequested => "stop_requested",
            Self::PauseRequested => "pause_requested",
            Self::UnpauseRequested => "unpause_requested",
            Self::FreezeRequested => "freeze_requested",
            Self::SnapshotRequested => "snapshot_requested",
            Self::WakeRequested => "wake_requested",
            Self::DetachRequested => "detach_requested",
            Self::RestartRequested => "restart_requested",
            Self::ResetRequested => "reset_requested",
            Self::RecreateRequested => "recreate_requested",
            Self::DestroyRequested => "destroy_requested",
            Self::Destroyed => "destroyed",
            Self::Error => "error",
        }
    }
}

/// 工作流级沙箱隔离与生命周期策略声明。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxSpec {
    /// 沙箱生命周期模式（默认 `ephemeral` 即用即销毁；可选 `persistent` 常驻沙盒）。
    #[serde(default)]
    pub mode: SandboxMode,
    /// 隔离驱动标识（支持 `auto` / `os_sandbox` / `docker` / `cow` / `passthrough`）。
    #[serde(default)]
    pub driver: String,
    /// 可选：引用的沙箱环境模板（Profile）键名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_ref: Option<String>,
    /// 关联的常驻沙盒键（`persistent` 模式下为绑定目标；`ephemeral` 模式下可选作 CoW 种子母版）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_ref: Option<String>,
    /// 容器沙盒基础镜像（`docker` 驱动下生效，缺省采用平台配置默认镜像）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// 容器工作目录（默认 `/workspace`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// 网络隔离模式（默认 `none`；配置 `allowed_domains` 时自动升为 `allowlist`）。
    #[serde(default)]
    pub network_mode: crate::sandbox_ext::SandboxNetworkMode,
    /// 网络出口允许域名白名单（空表示默认禁止外网）。
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// 是否启用写时复制或独立工作区隔离。
    #[serde(default)]
    pub isolated_workspace: bool,
    /// 初始化命令列表（常驻沙盒首次建置/重置，或即用即销毁沙盒创建时执行）。
    #[serde(default)]
    pub init_commands: Vec<String>,
    /// 可选容器 CPU 核数上限（如 `"2.0"`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_limit: Option<String>,
    /// 可选容器内存上限（MB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// 可选容器最大进程数限制（默认 256）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<u32>,
    /// 可选工作区磁盘配额（MB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_limit_mb: Option<u64>,
    /// 可选 `/dev/shm` 大小（MB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_size_mb: Option<u64>,
    /// 可选 GPU 数量请求。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_count: Option<u32>,
    /// 单次命令/exec 默认超时（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_timeout_secs: Option<u64>,
    /// 常驻沙箱空闲自动停止 TTL（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ttl_secs: Option<u64>,
    /// 镜像拉取策略。
    #[serde(default)]
    pub pull_policy: crate::sandbox_ext::SandboxPullPolicy,
    /// 可选镜像仓库凭据名称（Vault 引用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_credential_ref: Option<String>,
    /// 配置漂移策略。
    #[serde(default)]
    pub drift_policy: crate::sandbox_ext::SandboxDriftPolicy,
    /// 容器内 Agent 调用 LLM 的转发模式。
    #[serde(default)]
    pub llm_relay_mode: crate::sandbox_ext::SandboxLlmRelayMode,
    /// 环境变量与 Vault 凭据引用。
    #[serde(default)]
    pub env: crate::sandbox_ext::SandboxEnvSpec,
    /// 额外卷/缓存/绑定挂载。
    #[serde(default)]
    pub mounts: Vec<crate::sandbox_ext::SandboxMountSpec>,
    /// 端口映射（仅常驻沙箱调试使用）。
    #[serde(default)]
    pub ports: Vec<crate::sandbox_ext::SandboxPortSpec>,
    /// DNS 服务器覆写列表。
    #[serde(default)]
    pub dns: Vec<String>,
    /// 额外 `/etc/hosts` 条目。
    #[serde(default)]
    pub extra_hosts: Vec<String>,
    /// 容器安全加固策略（默认非 root、`cap_drop: [ALL]`、`no_new_privileges: true`）。
    #[serde(default)]
    pub security: crate::sandbox_ext::SandboxSecuritySpec,
    /// 自定义启动命令（缺省 `["sleep", "infinity"]`）。
    #[serde(default)]
    pub entrypoint: Vec<String>,
    /// 自定义 Docker labels。
    #[serde(default)]
    pub labels: std::collections::BTreeMap<String, String>,
    /// 可选：四级快照空闲自动降级与热回收策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_tier_policy: Option<SandboxIdleTierPolicy>,
}

impl SandboxSpec {
    /// 解析驱动标识；未知驱动返回 `None`。
    pub fn resolved_driver(&self) -> Option<SandboxDriver> {
        SandboxDriver::parse(&self.driver)
    }

    /// 返回生效的网络模式：显式声明 `allowlist` 或存在白名单域名且未设为 `bridge`/`host` 时生效。
    pub fn effective_network_mode(&self) -> crate::sandbox_ext::SandboxNetworkMode {
        use crate::sandbox_ext::SandboxNetworkMode;
        if self.network_mode == SandboxNetworkMode::None && !self.allowed_domains.is_empty() {
            SandboxNetworkMode::Allowlist
        } else {
            self.network_mode
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_spec_defaults_to_ephemeral_and_auto_driver() {
        let spec: SandboxSpec = serde_json::from_str("{}").unwrap();
        assert_eq!(spec.mode, SandboxMode::Ephemeral);
        assert_eq!(spec.resolved_driver(), Some(SandboxDriver::Auto));
        assert_eq!(
            spec.effective_network_mode(),
            crate::sandbox_ext::SandboxNetworkMode::None
        );
    }

    #[test]
    fn sandbox_spec_roundtrips_persistent_mode() {
        let spec = SandboxSpec {
            mode: SandboxMode::Persistent,
            driver: "docker".to_string(),
            sandbox_ref: Some("backend-dev".to_string()),
            image: Some("zhuye-flow-sandbox:latest".to_string()),
            allowed_domains: vec!["github.com".to_string()],
            isolated_workspace: true,
            init_commands: vec!["git status".to_string()],
            cpu_limit: Some("2.0".to_string()),
            memory_mb: Some(2048),
            ..Default::default()
        };
        let raw = serde_json::to_string(&spec).unwrap();
        let back: SandboxSpec = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, spec);
        assert_eq!(
            back.effective_network_mode(),
            crate::sandbox_ext::SandboxNetworkMode::Allowlist
        );
    }
}
