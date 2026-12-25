//! Docker 容器沙箱扩展配置、三层覆写补丁与运行控制台观测契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 沙箱网络隔离模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxNetworkMode {
    /// 完全断网（`--network none`）；LLM 调用走 Worker 侧 stdio 中继。
    #[default]
    None,
    /// 受控出口白名单模式（`--internal` 网络 + 域名白名单代理，禁私网/元数据 IP）。
    Allowlist,
    /// 标准桥接网络（需策略允许）。
    Bridge,
    /// 宿主机网络（仅特权策略允许）。
    Host,
}

impl SandboxNetworkMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Allowlist => "allowlist",
            Self::Bridge => "bridge",
            Self::Host => "host",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "none" => Some(Self::None),
            "allowlist" => Some(Self::Allowlist),
            "bridge" => Some(Self::Bridge),
            "host" => Some(Self::Host),
            _ => None,
        }
    }
}

/// 镜像拉取策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxPullPolicy {
    /// 本地不存在时拉取（默认）。
    #[default]
    IfNotPresent,
    /// 每次创建或重建时拉取最新镜像。
    Always,
    /// 仅使用本地镜像，禁止拉取。
    Never,
}

impl SandboxPullPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IfNotPresent => "if_not_present",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

/// 容器配置哈希漂移处理策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxDriftPolicy {
    /// 记录告警并继续复用（默认兼容既有常驻沙箱）。
    #[default]
    Warn,
    /// 保留挂载卷数据并自动重建容器以对齐新配置。
    Recreate,
    /// 严格报错阻断，要求用户显式重建。
    StrictFail,
}

impl SandboxDriftPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Recreate => "recreate",
            Self::StrictFail => "strict_fail",
        }
    }
}

/// 容器内 Agent 访问 LLM 的转发模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLlmRelayMode {
    /// 经 Worker 侧 stdio 协议中继（容器无需持有真实上游 LLM Key，推荐）。
    #[default]
    WorkerRelay,
    /// 在容器内经 `allowed_domains` 出口代理直连上游。
    ProxyDirect,
}

/// 沙箱卷/缓存/绑定挂载声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxMountSpec {
    /// 源名称（命名卷名、受信缓存键或受限宿主机路径）。
    pub source: String,
    /// 容器内绝对目标路径。
    pub target: String,
    /// 是否只读挂载。
    #[serde(default)]
    pub read_only: bool,
    /// 挂载类型：`volume` / `cache` / `bind` / `tmpfs`。
    #[serde(default = "default_mount_kind")]
    pub kind: String,
}

fn default_mount_kind() -> String {
    "volume".to_string()
}

/// 沙箱端口映射声明（仅常驻沙箱控制台/调试场景按需使用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxPortSpec {
    pub host_port: u16,
    pub container_port: u16,
    #[serde(default = "default_port_proto")]
    pub protocol: String,
}

fn default_port_proto() -> String {
    "tcp".to_string()
}

/// 环境变量与凭据引用声明（敏感值不入 `SandboxSpec` 明文 JSON）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxEnvSpec {
    /// 非敏感明文环境变量键值对。
    #[serde(default)]
    pub plain: BTreeMap<String, String>,
    /// 引用 Vault 凭据的名称映射：`ENV_KEY -> credential_name`。
    #[serde(default)]
    pub secret_refs: BTreeMap<String, String>,
}

/// 容器安全加固策略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxSecuritySpec {
    /// 运行用户（默认非 root `"1000:1000"`）。
    #[serde(
        default = "default_non_root_user",
        skip_serializing_if = "Option::is_none"
    )]
    pub user: Option<String>,
    /// 是否启用只读根文件系统。
    #[serde(default)]
    pub read_only_rootfs: bool,
    /// 额外添加的 Linux Capabilities（须在平台白名单内）。
    #[serde(default)]
    pub cap_add: Vec<String>,
    /// 移除的 Linux Capabilities（默认 `["ALL"]`）。
    #[serde(default = "default_cap_drop")]
    pub cap_drop: Vec<String>,
    /// 是否启用 `no-new-privileges`（默认 `true`）。
    #[serde(default = "default_true")]
    pub no_new_privileges: bool,
    /// 可选 Seccomp 配置路径或标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seccomp_profile: Option<String>,
}

fn default_non_root_user() -> Option<String> {
    Some("1000:1000".to_string())
}

fn default_cap_drop() -> Vec<String> {
    vec!["ALL".to_string()]
}

fn default_true() -> bool {
    true
}

impl Default for SandboxSecuritySpec {
    fn default() -> Self {
        Self {
            user: default_non_root_user(),
            read_only_rootfs: false,
            cap_add: Vec::new(),
            cap_drop: default_cap_drop(),
            no_new_privileges: true,
            seccomp_profile: None,
        }
    }
}

/// 字段级沙箱覆写补丁（用于 `extends` 继承、Run 启动覆盖与单节点覆盖）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxOverridePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_mode: Option<SandboxNetworkMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_domains: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated_workspace: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init_commands: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_limit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_limit_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_size_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ttl_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_policy: Option<SandboxPullPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_policy: Option<SandboxDriftPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_relay_mode: Option<SandboxLlmRelayMode>,
    #[serde(default)]
    pub env: SandboxEnvSpec,
    #[serde(default)]
    pub mounts: Vec<SandboxMountSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<SandboxSecuritySpec>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// 容器运行时 Inspect 脱敏快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxRuntimeSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_status: Option<String>,
    #[serde(default)]
    pub oom_killed: bool,
    #[serde(default)]
    pub restart_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_hash: Option<String>,
    #[serde(default)]
    pub drifted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default)]
    pub read_only_rootfs: bool,
    #[serde(default)]
    pub mounts: Vec<SandboxMountSpec>,
    #[serde(default)]
    pub env_keys: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probed_at: Option<DateTime<Utc>>,
}

/// 容器资源监控采样点。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SandboxStatsSample {
    pub cpu_percent: f64,
    pub memory_used_bytes: u64,
    pub memory_limit_bytes: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    pub block_read_bytes: u64,
    pub block_write_bytes: u64,
    pub pids: u64,
    #[serde(default)]
    pub workspace_disk_bytes: u64,
    pub sampled_at: DateTime<Utc>,
}

/// 容器内单条进程快照（来自 `docker top`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProcessEntry {
    pub pid: String,
    pub user: String,
    #[serde(default)]
    pub cpu: String,
    #[serde(default)]
    pub mem: String,
    pub command: String,
}

/// 容器日志增量块。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLogChunk {
    pub stream: String,
    pub line: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
}

/// GC 清理计划单项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxGcItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<Uuid>,
    pub target: String,
    pub action: String,
    pub reason: String,
    pub bytes: u64,
}

/// 沙箱与工作区磁盘配额 GC 报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxGcReport {
    pub dry_run: bool,
    pub total_items: usize,
    pub total_bytes_reclaimed: u64,
    pub skipped_active: usize,
    #[serde(default)]
    pub items: Vec<SandboxGcItem>,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Worker 探测上报的 Docker 运行时环境摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerRuntimeInfo {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_driver: Option<String>,
    #[serde(default)]
    pub default_image: String,
    #[serde(default)]
    pub default_image_present: bool,
    #[serde(default)]
    pub local_images: Vec<String>,
    #[serde(default)]
    pub managed_container_count: usize,
    #[serde(default)]
    pub disk_free_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}
