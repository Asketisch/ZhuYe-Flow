#![deny(warnings)]
//! 节点执行器注册表、执行上下文与内置共享原语。

pub mod agent;
mod agent_verify;
pub mod artifact;
pub(crate) mod cmd_exec;
pub mod control;
pub mod discussion;
pub mod git;
pub mod git_auth;
pub mod http;
pub mod sandbox;
pub mod shell;
pub mod toolhub;
pub mod toolhub_verify;
pub mod transform;

pub use sandbox::ActiveSandbox;

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flow_harness::HarnessRegistry;
use flow_protocol::{
    CapabilityRequestPayload, DynamicSubflowPayload, FlowEvent, GateResult, NodeSpec, TokenUsage,
    WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 节点执行错误类型。
#[derive(Debug, Error)]
pub enum NodeError {
    #[error("未知节点执行器: {0}")]
    UnknownExecutor(String),
    #[error("节点配置无效: {0}")]
    InvalidConfig(String),
    #[error("执行失败: {0}")]
    Execution(String),
    #[error("执行超时（{0}s）")]
    Timeout(u64),
    #[error("执行被取消")]
    Cancelled,
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
}

/// 单个节点执行期间的运行时上下文。
pub struct NodeRunContext {
    /// 所属 Run ID。
    pub run_id: Uuid,
    /// 当前节点第几次尝试（从 1 开始）。
    pub attempt: i32,
    /// 经过严格模板渲染后的局部与共享变量。
    pub rendered_config: serde_json::Value,
    /// 只读全局与上游变量快照。
    pub workflow_vars: BTreeMap<String, serde_json::Value>,
    /// 已解密的运行期环境变量（从凭据池或显式注入获得）。
    pub env: BTreeMap<String, String>,
    /// 冻结工作流与目录资产快照。
    pub snapshot: WorkflowSnapshot,
    /// 节点工作区目录。
    pub workspace_dir: PathBuf,
    /// 节点级隔离临时目录。
    pub scratch_dir: PathBuf,
    /// 可选：本地产物卷根目录（供 WASM 工具解析 `local://` 产物路径）。
    pub artifact_root_dir: Option<PathBuf>,
    /// 当前节点生效的沙箱运行时上下文（常驻或即用即销毁）。
    pub sandbox: ActiveSandbox,
    /// 可用的 Agent Harness 注册中心。
    pub harnesses: Arc<HarnessRegistry>,
    /// 事件输出通道。
    pub event_tx: mpsc::Sender<FlowEvent>,
    /// 协作取消令牌。
    pub cancel: CancellationToken,
}

/// 单节点标准化执行结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NodeOutput {
    /// 写入上下文并落库的结构化输出字段。
    pub outputs: BTreeMap<String, serde_json::Value>,
    /// 门禁或校验结论。
    pub gate_result: Option<GateResult>,
    /// Token 与成本累计用量。
    pub usage: TokenUsage,
    /// 可选：节点执行期间上报的动态能力扩展请求（触发独立造工具工作流）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_request: Option<CapabilityRequestPayload>,
    /// 可选：节点执行期间上报的动态子工作流调用请求（挂起父流并唤醒续跑）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subflow_request: Option<DynamicSubflowPayload>,
}

/// 节点执行器 Trait。
#[async_trait]
pub trait NodeExecutor: Send + Sync {
    /// 返回执行器唯一标识（如 `shell` / `http` / `git` / `agent`）。
    fn kind(&self) -> &'static str;

    /// 执行单个节点逻辑。
    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError>;
}

/// 节点执行器注册表。
#[derive(Default)]
pub struct NodeRegistry {
    executors: HashMap<String, Arc<dyn NodeExecutor>>,
}

impl NodeRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 创建包含全部内置 Task / Agent / Join 执行器的注册表。
    pub fn with_defaults() -> Self {
        let mut reg = Self::new();
        reg.register(Arc::new(shell::ShellExecutor));
        reg.register(Arc::new(http::HttpExecutor::new()));
        reg.register(Arc::new(git::GitExecutor));
        reg.register(Arc::new(artifact::ArtifactExecutor));
        reg.register(Arc::new(transform::TransformExecutor));
        reg.register(Arc::new(toolhub::ToolHubExecExecutor));
        reg.register(Arc::new(toolhub_verify::ToolHubVerifyExecutor));
        reg.register(Arc::new(discussion::DiscussionNodeExecutor));
        reg.register(Arc::new(agent::AgentNodeExecutor));
        reg.register(Arc::new(control::JoinExecutor));
        reg
    }

    /// 注册或覆盖一个执行器。
    pub fn register(&mut self, exec: Arc<dyn NodeExecutor>) {
        self.executors.insert(exec.kind().to_string(), exec);
    }

    /// 按名称检索执行器。
    pub fn get(&self, kind: &str) -> Result<Arc<dyn NodeExecutor>, NodeError> {
        self.executors
            .get(kind)
            .cloned()
            .ok_or_else(|| NodeError::UnknownExecutor(kind.to_string()))
    }
}

/// 校验并拼接工作区内相对路径，阻止路径穿越、符号链接逃逸与越界写。
pub fn resolve_workspace_rel_path(workspace: &Path, raw: &str) -> Result<PathBuf, NodeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NodeError::InvalidConfig("路径不能为空".to_string()));
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(NodeError::InvalidConfig(format!(
            "检测到非法越界路径: {trimmed}"
        )));
    }
    // 逐级检查已存在的目录与目标自身，严禁通过工作区内符号链接读写宿主机敏感文件。
    let mut cur = workspace.to_path_buf();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            if let Ok(meta) = std::fs::symlink_metadata(&cur)
                && meta.file_type().is_symlink()
            {
                return Err(NodeError::InvalidConfig(format!(
                    "路径 `{trimmed}` 包含符号链接，禁止越界访问"
                )));
            }
        }
    }
    let full = workspace.join(rel);
    if let Ok(canon_root) = std::fs::canonicalize(workspace) {
        let mut probe = full.as_path();
        while !probe.exists() {
            match probe.parent() {
                Some(p) => probe = p,
                None => break,
            }
        }
        if probe.exists() {
            let canon_probe = std::fs::canonicalize(probe).map_err(|e| {
                NodeError::InvalidConfig(format!("解析工作区路径 `{trimmed}` 失败: {e}"))
            })?;
            if !canon_probe.starts_with(&canon_root) {
                return Err(NodeError::InvalidConfig(format!(
                    "路径 `{trimmed}` 规范化后逃逸出工作区边界"
                )));
            }
        }
    }
    Ok(full)
}

/// 从路由旁路文件中读取路由标签（每行一条或 JSON 对象 `{ "route": [...] }`）。
pub async fn read_route_file(path: &Path) -> Vec<String> {
    let Ok(raw) = tokio::fs::read_to_string(path).await else {
        return vec![];
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return vec![];
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(arr) = val.get("route").and_then(|r| r.as_array())
    {
        return arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    trimmed
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// 按节点超时策略计算 `Duration`。
pub fn resolve_timeout(node: &NodeSpec, default_secs: u64) -> Duration {
    Duration::from_secs(node.policy.timeout_secs.unwrap_or(default_secs).max(1))
}
