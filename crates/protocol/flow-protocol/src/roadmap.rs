//! P1–P2 演进路线图公共契约类型（多态指派、增量图操作、调试运行、认领漏斗与进化归因）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{EdgeSpec, NodeSpec, WorkflowMetadata};

/// 需求责任人多态类型（成员 / Agent 角色 / 协作组）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActorAssigneeType {
    #[default]
    User,
    AgentRole,
    Squad,
}

impl ActorAssigneeType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::AgentRole => "agent_role",
            Self::Squad => "squad",
        }
    }
}

/// 运行实例种类：标准生产运行 / 单节点调试运行 / 检查点分叉回放。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    #[default]
    Standard,
    SingleNodeDebug,
    ForkReplay,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::SingleNodeDebug => "single_node_debug",
            Self::ForkReplay => "fork_replay",
        }
    }
}

/// 调试态运行覆盖选项（Pin Data 与单节点试跑目标严禁写入正式发布快照）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebugRunOptions {
    #[serde(default)]
    pub debug_mode: bool,
    #[serde(default)]
    pub pinned_outputs: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node_id: Option<String>,
}

/// Studio AI 增量图编排操作（严禁整图重写误删手写脚本与节点坐标）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GraphPatchOp {
    AddNode {
        node: Box<NodeSpec>,
    },
    UpdateNode {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_prompt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    RemoveNode {
        node_id: String,
    },
    AddEdge {
        edge: EdgeSpec,
    },
    RemoveEdge {
        source: String,
        target: String,
    },
    UpdateMetadata {
        metadata: WorkflowMetadata,
    },
}

/// 长脚本省略占位符标记（增量编排助手遇到此占位符时必须保留原脚本）。
pub const OMITTED_SCRIPT_PLACEHOLDER: &str = "<<OMITTED_PRESERVE_EXISTING>>";

/// 评论分层类型（支持人类讨论 / Agent 摘要 / 过程轨迹 / 系统事件隔离）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommentEntryKind {
    #[default]
    HumanComment,
    AgentSummary,
    AgentTrace,
    SystemEvent,
}

/// 解析出的跨实体引用目标（供自动反向引用同步）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedEntityRef {
    pub dst_type: String,
    pub dst_id: String,
    pub excerpt: String,
}

/// Run 分叉请求契约。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkRunSpec {
    pub source_run_id: Uuid,
    pub at_node_id: String,
    #[serde(default)]
    pub variables_patch: BTreeMap<String, Value>,
    #[serde(default)]
    pub reason: String,
}

/// 认领决策漏斗结果闭集。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimOutcome {
    Claimed,
    Skipped,
    Empty,
    Deferred,
}

/// 认领决策原因闭集（区分真无任务与围栏/能力位/租约竞争）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimReason {
    Ok,
    NoQueuedRuns,
    ConcurrencyFence,
    CapabilityMismatch,
    LeaseContention,
    PreparePending,
}

/// 远程执行机能力位枚举字符串常量。
pub const RUNNER_CAP_DOCKER_EXEC: &str = "docker-exec-v1";
pub const RUNNER_CAP_WORKTREE: &str = "worktree-v1";
pub const RUNNER_CAP_ACP: &str = "acp-v1";
pub const RUNNER_CAP_EGRESS_PROXY: &str = "egress-proxy-v1";

/// Beta-Binomial 后验质量评分摘要（用于 RSI 进化归因与灰度判定）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BetaBinomialScore {
    pub alpha: f64,
    pub beta: f64,
    pub posterior_mean: f64,
    pub sample_weight: f64,
    pub half_life_days: f64,
}
