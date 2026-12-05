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
            Self::Cow => "cow",
            Self::Passthrough => "passthrough",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "os_sandbox" => Some(Self::OsSandbox),
            "docker" => Some(Self::Docker),
            "cow" => Some(Self::Cow),
            "passthrough" => Some(Self::Passthrough),
            _ => None,
        }
    }
}

/// 沙箱实例运行时状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxStatus {
    #[default]
    Provisioning,
    Ready,
    Busy,
    Stopped,
    StopRequested,
    ResetRequested,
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
            Self::Stopped => "stopped",
            Self::StopRequested => "stop_requested",
            Self::ResetRequested => "reset_requested",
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
    /// 关联的常驻沙盒键（`persistent` 模式下为绑定目标；`ephemeral` 模式下可选作 CoW 种子母版）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_ref: Option<String>,
    /// 容器沙盒基础镜像（`docker` 驱动下生效，缺省采用平台配置默认镜像）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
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
}

impl SandboxSpec {
    /// 解析驱动标识；未知驱动返回 `None`。
    pub fn resolved_driver(&self) -> Option<SandboxDriver> {
        SandboxDriver::parse(&self.driver)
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
        };
        let raw = serde_json::to_string(&spec).unwrap();
        let back: SandboxSpec = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, spec);
    }
}
