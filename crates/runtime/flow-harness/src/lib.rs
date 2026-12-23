#![deny(warnings)]
//! Agent Harness 统一抽象层与注册中心。
//!
//! 屏蔽 `ZhuYe` 进程内原生引擎、离线确定性 `MockHarness` 与外部 CLI Harness 的差异，
//! 为节点执行器提供统一的任务投递、上下文注入、事件标准化与门禁回收接口。

pub mod external;
pub mod mcp_bridge;
pub mod mock;
pub mod native_endpoints;
pub mod sandbox_agent_exec;
pub mod zhuye_native;
pub mod zhuye_tools;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use flow_protocol::{
    AgentRoleSpec, FlowEvent, GateResult, McpServerSpec, RuleSpec, SkillSpec, TokenUsage,
};

pub use external::{ExternalCliHarness, ExternalProvider};
pub use mock::MockHarness;
pub use zhuye_native::ZhuYeNativeHarness;

/// Harness 运行能力声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCapabilities {
    /// 唯一标识（例如 `zhuye`、`mock`、`claude-code`、`codex`、`cursor`、`opencode`）。
    pub id: String,
    /// 前端展示名。
    pub display_name: String,
    /// 是否进程内直接嵌入运行（无需派生外部子进程）。
    pub in_process: bool,
    /// 是否支持流式事件。
    pub supports_streaming: bool,
    /// 是否支持注入 MCP Server。
    pub supports_mcp: bool,
    /// 是否支持生命周期 Hooks。
    pub supports_hooks: bool,
}

/// Harness 向外上报 `GateResult` 的异步接收通道。
#[async_trait]
pub trait GateResultSink: Send + Sync {
    /// 提交结构化门禁裁决。
    async fn submit(&self, result: GateResult) -> Result<(), HarnessError>;
}

/// 基于内存锁的默认 [`GateResultSink`] 实现（供节点执行器与测试复用）。
#[derive(Default)]
pub struct MemoryGateSink {
    slot: Mutex<Option<GateResult>>,
}

impl MemoryGateSink {
    /// 构造空门禁接收器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 取出已提交的门禁裁决。
    pub fn take(&self) -> Option<GateResult> {
        self.slot.lock().take()
    }

    /// 查看最近提交的门禁裁决快照。
    pub fn peek(&self) -> Option<GateResult> {
        self.slot.lock().clone()
    }
}

#[async_trait]
impl GateResultSink for MemoryGateSink {
    async fn submit(&self, result: GateResult) -> Result<(), HarnessError> {
        *self.slot.lock() = Some(result);
        Ok(())
    }
}

/// Harness 错误枚举。
#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("Harness 初始化失败: {0}")]
    Init(String),
    #[error("Harness 执行失败: {0}")]
    Execution(String),
    #[error("未找到已注册的 Harness: {0}")]
    NotFound(String),
    #[error("Harness 执行已取消")]
    Cancelled,
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
}

/// 调用 `AgentHarness` 时的上下文载荷。
pub struct HarnessInvocation {
    /// 所属 Run ID。
    pub run_id: Uuid,
    /// 所属节点 ID。
    pub node_id: String,
    /// 渲染后的完整任务提示词。
    pub prompt: String,
    /// 节点工作区目录。
    pub workspace_dir: PathBuf,
    /// Run/节点级临时隔离目录。
    pub scratch_dir: PathBuf,
    /// 指定模型标识。
    pub model: Option<String>,
    /// 指定思考强度。
    pub effort: Option<String>,
    /// 可选绑定的 Agent 角色定义。
    pub role: Option<AgentRoleSpec>,
    /// 是否强制只读模式（覆盖角色默认）。
    pub readonly: bool,
    /// 节点关联的技能定义清单（会物化到临时目录并装载）。
    pub skills: Vec<SkillSpec>,
    /// 节点关联的 MCP Server 清单。
    pub mcp_servers: Vec<McpServerSpec>,
    /// 按优先级解析后的角色工程规则清单。
    pub rules: Vec<RuleSpec>,
    /// 可选：若在 Docker 沙箱容器内运行，则指定目标容器名。
    pub docker_container: Option<String>,
    /// 供原生工具 `workflow_get_var` 读取的工作流只读变量快照。
    pub workflow_vars: BTreeMap<String, serde_json::Value>,
    /// 已解密的运行期环境变量（供工具或子进程安全消费）。
    pub env: BTreeMap<String, String>,
    /// 门禁提交回调。
    pub gate_sink: Arc<dyn GateResultSink>,
    /// 标准事件流发送通道。
    pub event_tx: mpsc::Sender<FlowEvent>,
    /// 协作取消令牌。
    pub cancel: CancellationToken,
}

/// `AgentHarness` 单次执行的标准化返回。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarnessOutcome {
    /// 经过密钥脱敏处理的最终文本输出。
    pub final_output: String,
    /// Token 与成本累计统计。
    pub usage: TokenUsage,
    /// 可选：标准错误摘要（即使退出码为 0 也保留脱敏片段）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_excerpt: Option<String>,
    /// 工具调用计数。
    #[serde(default)]
    pub tool_call_count: u64,
    /// 对话回合计数。
    #[serde(default)]
    pub turn_count: u64,
    /// 实际执行耗时（毫秒）。
    #[serde(default)]
    pub duration_ms: u64,
    /// 可选会话标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// 可选归档的 Rollout/Trace URI。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout_uri: Option<String>,
}

/// Agent 执行适配器抽象接口。
#[async_trait]
pub trait AgentHarness: Send + Sync {
    /// 返回适配器元数据与能力清单。
    fn capabilities(&self) -> HarnessCapabilities;

    /// 健康检查（如检测子进程二进制是否存在）。
    async fn health_check(&self) -> Result<(), HarnessError>;

    /// 执行一次完整的 Agent 任务回合。
    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError>;
}

/// 线程安全的 Harness 注册中心。
#[derive(Default)]
pub struct HarnessRegistry {
    harnesses: RwLock<BTreeMap<String, Arc<dyn AgentHarness>>>,
}

impl HarnessRegistry {
    /// 创建空注册中心。
    pub fn new() -> Self {
        Self::default()
    }

    /// 创建包含默认内建适配器（`zhuye` 与 `mock`）的注册中心。
    pub fn with_defaults() -> Self {
        let reg = Self::new();
        reg.register(Arc::new(ZhuYeNativeHarness::new()));
        reg.register(Arc::new(MockHarness::new()));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::ClaudeCode,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(ExternalProvider::Codex)));
        reg.register(Arc::new(ExternalCliHarness::new(ExternalProvider::Cursor)));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::OpenCode,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::CodeBuddy,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::KimiCode,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::DeepSeek,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(ExternalProvider::Pi)));
        reg.register(Arc::new(ExternalCliHarness::new(
            ExternalProvider::Antigravity,
        )));
        reg.register(Arc::new(ExternalCliHarness::new(ExternalProvider::ZCode)));
        reg
    }

    /// 注册或替换一个 Harness 适配器。
    pub fn register(&self, harness: Arc<dyn AgentHarness>) {
        let id = harness.capabilities().id;
        self.harnesses.write().insert(id, harness);
    }

    /// 根据标识获取 Harness 适配器。
    pub fn get(&self, id: &str) -> Result<Arc<dyn AgentHarness>, HarnessError> {
        self.harnesses
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| HarnessError::NotFound(id.to_string()))
    }

    /// 列出所有已注册 Harness 及其能力声明。
    pub fn list_capabilities(&self) -> Vec<HarnessCapabilities> {
        self.harnesses
            .read()
            .values()
            .map(|h| h.capabilities())
            .collect()
    }
}

#[cfg(test)]
mod catalog_parity_tests {
    use super::*;

    /// 防漂移：注册中心默认适配器与 L0 执行器目录必须一一对应。
    #[test]
    fn registry_matches_protocol_harness_catalog() {
        let mut registry: std::collections::BTreeMap<String, HarnessCapabilities> =
            HarnessRegistry::with_defaults()
                .list_capabilities()
                .into_iter()
                .map(|c| (c.id.clone(), c))
                .collect();
        for (id, display, in_process) in flow_protocol::SUPPORTED_HARNESSES {
            let caps = registry
                .remove(*id)
                .unwrap_or_else(|| panic!("目录条目 `{id}` 未在注册中心注册"));
            assert_eq!(caps.display_name, *display, "`{id}` 展示名不一致");
            assert_eq!(caps.in_process, *in_process, "`{id}` 进程内标记不一致");
        }
        assert!(
            registry.is_empty(),
            "注册中心存在目录外的适配器: {:?}",
            registry.keys().collect::<Vec<_>>()
        );
    }
}
