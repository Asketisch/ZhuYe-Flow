//! 工作区检查、在线编辑、Git Diff 与统计分析共享契约。

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 工作区目录树条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTreeEntry {
    /// 相对工作区根目录的路径（POSIX `/` 分隔）。
    pub path: String,
    /// 条目名称。
    pub name: String,
    /// 类型：`file` | `dir`。
    pub kind: String,
    /// 文件字节大小（目录为 0）。
    pub size_bytes: u64,
}

/// 工作区文件读取响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileContent {
    /// 相对路径。
    pub path: String,
    /// 文件内容 SHA-256 十六进制摘要（用于乐观锁保存）。
    pub sha256: String,
    /// 字节长度。
    pub size_bytes: u64,
    /// 是否为 UTF-8 文本文件。
    pub is_text: bool,
    /// 文本正文（二进制文件为空）。
    #[serde(default)]
    pub content: String,
}

/// 工作区单文件变更摘要（来自 Git porcelain 状态）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceGitChange {
    pub path: String,
    pub index_status: String,
    pub worktree_status: String,
}

/// 工作区 Git Diff 与提交摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDiffSummary {
    /// 是否为有效 Git 仓库目录。
    pub is_git_repo: bool,
    /// 当前检出分支或 HEAD。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// 当前 HEAD Commit SHA。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    /// 基准对比分支（如有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// 相对基准分支领先的提交数。
    pub ahead_count: u64,
    /// 工作区变更文件列表。
    #[serde(default)]
    pub changes: Vec<WorkspaceGitChange>,
    /// 截断后的统一 diff 文本（包含未暂存与相对基准分支提交差异）。
    #[serde(default)]
    pub unified_diff: String,
}

/// 工作区文本搜索命中条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchHit {
    pub path: String,
    pub line: usize,
    pub snippet: String,
}

/// 工作区诊断命令执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceExecResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub timed_out: bool,
}

/// 单个工作流运营指标明细。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowMetricItem {
    pub workflow_id: Uuid,
    pub workflow_key: String,
    pub workflow_name: String,
    pub total_runs: i64,
    pub succeeded_runs: i64,
    pub failed_runs: i64,
    pub cancelled_runs: i64,
    pub active_runs: i64,
    pub success_rate: f64,
    pub avg_duration_ms: i64,
    pub total_reworks: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_cost_usd: f64,
}

/// 每日执行趋势桶。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsTrendPoint {
    pub day: String,
    pub total: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub tokens: i64,
    pub cost_usd: f64,
}

/// 全局/项目级统计分析快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsSnapshot {
    pub total_runs: i64,
    pub active_runs: i64,
    pub waiting_approvals: i64,
    pub succeeded_runs: i64,
    pub failed_runs: i64,
    pub cancelled_runs: i64,
    pub success_rate: f64,
    pub avg_duration_ms: i64,
    pub total_reworks: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_cache_read_tokens: i64,
    pub total_cost_usd: f64,
    #[serde(default)]
    pub delivery: crate::governance::BusinessDeliveryMetrics,
    #[serde(default)]
    pub by_domain: Vec<crate::governance::BusinessDomainReportItem>,
    #[serde(default)]
    pub workflows: Vec<WorkflowMetricItem>,
    #[serde(default)]
    pub trend: Vec<AnalyticsTrendPoint>,
}
