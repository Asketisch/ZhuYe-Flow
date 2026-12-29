//! Run、NodeRun、Approval、Credential 与 Preflight 运行期契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::catalog::{AgentRoleSpec, McpServerSpec, RuleSpec, SkillSpec};
use crate::gate::GateResult;
use crate::ir::WorkflowIr;
use crate::toolhub::ToolHubSpec;

/// 工作流 Run 整体状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    Paused,
    WaitingInput,
    WaitingApproval,
    /// 等待独立造工具工作流完成并热加载新工具。
    WaitingCapability,
    /// 等待子工作流 Run 完成并自动唤醒续跑。
    WaitingSubflow,
    Succeeded,
    Failed,
    Cancelled,
}

impl RunStatus {
    /// 判断是否为不可再调度的终态。
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// 判断是否为等待恢复的非终态挂起状态。
    pub fn is_suspended(self) -> bool {
        matches!(
            self,
            Self::Paused
                | Self::WaitingInput
                | Self::WaitingApproval
                | Self::WaitingCapability
                | Self::WaitingSubflow
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::WaitingInput => "waiting_input",
            Self::WaitingApproval => "waiting_approval",
            Self::WaitingCapability => "waiting_capability",
            Self::WaitingSubflow => "waiting_subflow",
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
    Paused,
    WaitingInput,
    WaitingApproval,
    /// 节点触发了动态能力扩展并正在等待独立造工具流完成。
    WaitingCapability,
    /// 节点触发了子工作流并正在挂起等待子工作流完成。
    WaitingSubflow,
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
            Self::Paused => "paused",
            Self::WaitingInput => "waiting_input",
            Self::WaitingApproval => "waiting_approval",
            Self::WaitingCapability => "waiting_capability",
            Self::WaitingSubflow => "waiting_subflow",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Reworked => "reworked",
            Self::Cancelled => "cancelled",
        }
    }
}

/// 人工审批或节点交互记录状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Guided,
    Rejected,
    Submitted,
    Continued,
    Jumped,
    /// 优雅跳过当前等待节点而不记为失败。
    Ignored,
    Cancelled,
}

/// 人工审批与节点交互提交的裁决类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// 批准通过，继续推进下游。
    Approve,
    /// 补充上下文引导当前节点重跑。
    Guide,
    /// 驳回打回至 `reject_to` 节点返工。
    Reject,
    /// 提交结构化输入表单。
    Submit,
    /// 从断点继续执行。
    Continue,
    /// 显式跳转到指定前置节点。
    Jump,
    /// 优雅跳过当前等待节点。
    Ignore,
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
    /// 产生该用量的执行器（Harness）标识，用于成本核算按费率匹配；历史数据为空串。
    #[serde(default)]
    pub provider: String,
    /// 产生该用量的模型标识，与 `provider` 共同定位费率卡条目；历史数据为空串。
    #[serde(default)]
    pub model: String,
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
        // 归属信息保留首个非空值；混合多模型时以首个出现者为准（成本投影按节点级用量分组，不受影响）。
        if self.provider.is_empty() {
            self.provider = other.provider.clone();
        }
        if self.model.is_empty() {
            self.model = other.model.clone();
        }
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
    /// 冻结（及运行期动态热挂载）的内置 ToolHub 工具快照。
    #[serde(default)]
    pub toolhub_tools: BTreeMap<String, ToolHubSpec>,
    /// 冻结的 Agent 节点运行时环境配置快照。
    #[serde(default)]
    pub runtime_profiles: BTreeMap<String, crate::runtime_profile::AgentRuntimeProfileSpec>,
    /// 冻结的命名沙箱配置模板快照。
    #[serde(default)]
    pub sandbox_profiles: BTreeMap<String, crate::sandbox::SandboxSpec>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head_sha: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub phase_timings: Vec<crate::observability::NodePhaseTiming>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_receipt: Option<crate::observability::NodeContextReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout_uri: Option<String>,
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
    /// 可选：稳定机器可读问题码（如 `orphan_node`、`duplicate_artifact`、`unknown_template_node`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// 可选：节点内触发问题的字段路径（如 `node_prompt`、`config.command`、`artifact_outputs`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_path: Option<String>,
    pub message: String,
}

impl PreflightIssue {
    /// 构造常规预检问题项（不含可选问题码与字段路径）。
    pub fn simple(
        severity: impl Into<String>,
        key: impl Into<String>,
        node_id: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: severity.into(),
            key: key.into(),
            node_id,
            code: None,
            field_path: None,
            message: message.into(),
        }
    }

    /// 构造携带稳定问题码与字段路径的预检问题项。
    pub fn detailed(
        severity: impl Into<String>,
        key: impl Into<String>,
        node_id: Option<String>,
        code: impl Into<String>,
        field_path: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: severity.into(),
            key: key.into(),
            node_id,
            code: Some(code.into()),
            field_path: field_path.map(str::to_string),
            message: message.into(),
        }
    }
}

/// 工作流启动前预检报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub ready: bool,
    pub issues: Vec<PreflightIssue>,
}
