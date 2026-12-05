//! Run、NodeRun、Approval、Credential 与 Preflight 运行期契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::catalog::{AgentRoleSpec, McpServerSpec, RuleSpec, SkillSpec};
use crate::gate::GateResult;
use crate::ir::WorkflowIr;

/// 工作流 Run 整体状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    Paused,
    WaitingApproval,
    Succeeded,
    Failed,
    Cancelled,
}

impl RunStatus {
    /// 判断是否为不可再调度的终态。
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::WaitingApproval => "waiting_approval",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// 单个节点执行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRunStatus {
    Pending,
    Running,
    WaitingApproval,
    Succeeded,
    Failed,
    Skipped,
    Reworked,
    Cancelled,
}

impl NodeRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::WaitingApproval => "waiting_approval",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Reworked => "reworked",
            Self::Cancelled => "cancelled",
        }
    }
}

/// 人工审批记录状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Guided,
    Rejected,
    Cancelled,
}

/// 人工审批提交的裁决类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// 批准通过，继续推进下游。
    Approve,
    /// 补充上下文引导当前或上游节点重跑。
    Guide,
    /// 驳回打回至 `reject_to` 节点返工。
    Reject,
}

/// 三级凭据隔离作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialScope {
    UserPersonal,
    ProjectShared,
    PlatformShared,
}

impl CredentialScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserPersonal => "user_personal",
            Self::ProjectShared => "project_shared",
            Self::PlatformShared => "platform_shared",
        }
    }
}

/// Token 用量与成本统计。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub reasoning_tokens: u64,
    pub cost_usd: f64,
}

impl TokenUsage {
    /// 累加另一份用量。
    pub fn add_assign(&mut self, other: &Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
        self.reasoning_tokens += other.reasoning_tokens;
        self.cost_usd += other.cost_usd;
    }
}

/// 条件边决策快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteDecision {
    /// 命中的路由标签。
    pub labels: Vec<String>,
    /// 选中的下游节点标识列表。
    pub selected_targets: Vec<String>,
    /// 被跳过未执行的下游节点标识列表。
    pub skipped_targets: Vec<String>,
}

/// Run 启动时冻结的不可变工作流与资产快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowSnapshot {
    /// 展开 `extends` 后的完整工作流 IR。
    pub workflow: WorkflowIr,
    /// 引用到的 Agent 角色定义冻结快照。
    #[serde(default)]
    pub roles: BTreeMap<String, AgentRoleSpec>,
    /// 引用到的技能快照。
    #[serde(default)]
    pub skills: BTreeMap<String, SkillSpec>,
    /// 引用到的 MCP Server 快照。
    #[serde(default)]
    pub mcp_servers: BTreeMap<String, McpServerSpec>,
    /// 引用到的规则资产冻结快照。
    #[serde(default)]
    pub rules: BTreeMap<String, RuleSpec>,
    /// 快照生成时间戳。
    pub frozen_at: DateTime<Utc>,
}

/// Run 运行时冻结的 Git 仓库与分支上下文。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunGitContext {
    pub repository_id: Uuid,
    pub repository_name: String,
    pub repo_url: String,
    pub base_branch: String,
    pub work_branch: String,
    pub checkout_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
}

/// Run 单节点实时状态摘要（供 API 与前端展示）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeRunRecord {
    pub id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    pub attempt: i32,
    pub rework_count: i32,
    pub status: NodeRunStatus,
    pub is_finally: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(default)]
    pub outputs: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_result: Option<GateResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_decision: Option<RouteDecision>,
    pub usage: TokenUsage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

/// 启动前预检问题项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightIssue {
    /// 级别：`error`（阻断启动）或 `warning`。
    pub severity: String,
    /// 关联组件或依赖键。
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub message: String,
}

/// 工作流启动前预检报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub ready: bool,
    pub issues: Vec<PreflightIssue>,
}
