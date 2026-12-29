//! 大节点进度聚合、阶段耗时、规范化失败/派发原因码、上下文回执与 Agent 轨迹契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::run::{NodeRunStatus, RunStatus, TokenUsage};

/// 规范化失败原因枚举：明确区分平台/基础设施侧与 Agent 进程侧。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    DockerUnavailable,
    ImagePullFailed,
    SandboxPrepareFailed,
    SandboxDriftRejected,
    EgressBlocked,
    QueuedExpired,
    IdleTimeout,
    WallTimeout,
    CancelRequested,
    GateFailed,
    ApprovalRejected,
    RuntimeOffline,
    AgentProviderError,
    AgentContextOverflow,
    AgentExecutionFailed,
    Unknown,
}

impl FailureReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DockerUnavailable => "docker_unavailable",
            Self::ImagePullFailed => "image_pull_failed",
            Self::SandboxPrepareFailed => "sandbox_prepare_failed",
            Self::SandboxDriftRejected => "sandbox_drift_rejected",
            Self::EgressBlocked => "egress_blocked",
            Self::QueuedExpired => "queued_expired",
            Self::IdleTimeout => "idle_timeout",
            Self::WallTimeout => "wall_timeout",
            Self::CancelRequested => "cancel_requested",
            Self::GateFailed => "gate_failed",
            Self::ApprovalRejected => "approval_rejected",
            Self::RuntimeOffline => "runtime_offline",
            Self::AgentProviderError => "agent_error.provider",
            Self::AgentContextOverflow => "agent_error.context_overflow",
            Self::AgentExecutionFailed => "agent_error.execution",
            Self::Unknown => "unknown",
        }
    }

    /// 是否源自 Agent 进程内部而非平台/调度基础设施。
    pub fn is_agent_error(&self) -> bool {
        self.as_str().starts_with("agent_error.")
    }

    /// 根据错误文本进行兜底分类（优先使用上游结构化原因）。
    pub fn classify_message(msg: &str) -> Self {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("docker")
            && (lower.contains("not found")
                || lower.contains("unavailable")
                || lower.contains("cannot connect"))
        {
            Self::DockerUnavailable
        } else if lower.contains("pull access denied")
            || lower.contains("image") && lower.contains("not found")
        {
            Self::ImagePullFailed
        } else if lower.contains("egress") || lower.contains("domain not allowed") {
            Self::EgressBlocked
        } else if lower.contains("drift") || lower.contains("漂移") {
            Self::SandboxDriftRejected
        } else if lower.contains("sandbox prepare") || lower.contains("准备沙箱失败") {
            Self::SandboxPrepareFailed
        } else if lower.contains("runtime offline") || lower.contains("运行时离线") {
            Self::RuntimeOffline
        } else if lower.contains("queued expired") || lower.contains("排队超时") {
            Self::QueuedExpired
        } else if lower.contains("idle timeout") || lower.contains("静默超时") {
            Self::IdleTimeout
        } else if lower.contains("context length")
            || lower.contains("context overflow")
            || lower.contains("context_too_long")
            || lower.contains("prompt is too long")
        {
            Self::AgentContextOverflow
        } else if lower.contains("auth failed")
            || lower.contains("[auth_failed]")
            || lower.contains("rate limited")
            || lower.contains("[rate_limited]")
            || lower.contains("overloaded")
            || lower.contains("provider error:")
            || lower.contains("[provider_error]")
            || lower.contains("sse parse:")
            || lower.contains("[sse_parse_error]")
            || lower.contains("[network_error]")
            || lower.contains("all credentials exhausted")
            || lower.contains("insufficient_quota")
            || lower.contains("quota_exhausted")
            || lower.contains("insufficient balance")
            || lower.contains("resource_exhausted")
            || lower.contains("usage_limit_reached")
            || lower.contains("http 401")
            || lower.contains("http 403")
            || lower.contains("http 429")
        {
            Self::AgentProviderError
        } else if lower.contains("timeout") || lower.contains("超时") {
            Self::WallTimeout
        } else if lower.contains("approval rejected") || lower.contains("审批驳回") {
            Self::ApprovalRejected
        } else if lower.contains("gate") || lower.contains("门禁") {
            Self::GateFailed
        } else if lower.contains("cancel") || lower.contains("取消") {
            Self::CancelRequested
        } else if lower.contains("invalid request:")
            || lower.contains("[invalid_request]")
            || lower.contains("turn 中止")
        {
            Self::AgentExecutionFailed
        } else {
            Self::Unknown
        }
    }
}

/// 稳定派发与运行时可用性原因码（供前端展示精确修复指引）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchReason {
    Ready,
    Queued,
    RuntimeOffline,
    DockerUnavailable,
    ImageMissing,
    CliUnusable,
    ProfileMissing,
    QuotaExceeded,
    SandboxPolicyDenied,
}

impl DispatchReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Queued => "queued",
            Self::RuntimeOffline => "runtime_offline",
            Self::DockerUnavailable => "docker_unavailable",
            Self::ImageMissing => "image_missing",
            Self::CliUnusable => "cli_unusable",
            Self::ProfileMissing => "profile_missing",
            Self::QuotaExceeded => "quota_exceeded",
            Self::SandboxPolicyDenied => "sandbox_policy_denied",
        }
    }
}

/// 单节点生命周期阶段耗时采样点（纯诊断用途）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodePhaseTiming {
    /// 阶段标识（如 `claimed`、`image_ready`、`container_ready`、`first_output` 等）。
    pub phase: String,
    pub recorded_at: DateTime<Utc>,
    /// 距上一记录阶段的毫秒数。
    pub phase_elapsed_ms: u64,
    /// 距开始计时的累计毫秒数。
    pub total_elapsed_ms: u64,
}

/// 节点执行上下文注入回执（脱敏审计快照，绝不含密钥值）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeContextReceipt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_ref: Option<String>,
    #[serde(default)]
    pub rule_keys: Vec<String>,
    #[serde(default)]
    pub skill_keys: Vec<String>,
    #[serde(default)]
    pub mcp_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_image_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_mode: Option<String>,
    /// 注入到容器/进程的环境变量**键名**（禁止存放取值）。
    #[serde(default)]
    pub injected_env_keys: Vec<String>,
    /// 注入的凭据名称（禁止存放取值）。
    #[serde(default)]
    pub injected_secret_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_instructions_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_instructions_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_profile_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_slot_container: Option<String>,
}

/// 门禁结果摘要（用于大节点卡片快速预览）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
}

/// SubFlow 关联子运行进度摘要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChildRunSummary {
    pub run_id: Uuid,
    pub workflow_id: Uuid,
    pub status: RunStatus,
    pub total_nodes: usize,
    pub completed_nodes: usize,
    pub usage: TokenUsage,
}

/// 大节点（Macro Node）聚合进度卡片数据（控制台默认视图真源）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroNodeProgress {
    pub node_id: String,
    pub title: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub is_finally: bool,
    pub enabled: bool,
    pub status: NodeRunStatus,
    pub attempt_count: i32,
    pub latest_attempt: i32,
    pub rework_count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub phase_timings: Vec<NodePhaseTiming>,
    pub usage: TokenUsage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_summary: Option<GateSummary>,
    pub artifact_count: usize,
    pub event_count: i64,
    pub tool_call_count: i64,
    pub steers_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_run: Option<ChildRunSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

/// 整条 Run 的默认大节点进度总览。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunProgressOverview {
    pub run_id: Uuid,
    pub status: RunStatus,
    pub total_nodes: usize,
    pub completed_nodes: usize,
    pub running_nodes: usize,
    pub waiting_nodes: usize,
    pub failed_nodes: usize,
    pub skipped_nodes: usize,
    pub progress_pct: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    pub usage_totals: TokenUsage,
    #[serde(default)]
    pub usage_by_model: BTreeMap<String, TokenUsage>,
    #[serde(default)]
    pub active_node_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_summary: Option<RunSandboxSummary>,
    #[serde(default)]
    pub nodes: Vec<MacroNodeProgress>,
    #[serde(default)]
    pub finally_nodes: Vec<MacroNodeProgress>,
}

/// Run 关联沙箱摘要（用于进度总览顶栏直达控制台）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSandboxSummary {
    pub id: Uuid,
    pub name: String,
    pub mode: String,
    pub driver: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_status: Option<String>,
}

/// Agent 执行轨迹结构化条目类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTraceKind {
    Phase,
    Thinking,
    Message,
    ToolCall,
    ToolResult,
    Command,
    Gate,
    Artifact,
    Diff,
    Steer,
    Manager,
    Error,
    Log,
}

/// 下钻时间线单条结构化轨迹条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentTraceItem {
    pub seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i32>,
    pub kind: AgentTraceKind,
    pub event_type: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_output_uri: Option<String>,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// 运行中节点引导指令记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSteerRecord {
    pub id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_attempt: Option<i32>,
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_message_covers_all_failure_reasons() {
        assert_eq!(
            FailureReason::classify_message("docker unavailable"),
            FailureReason::DockerUnavailable
        );
        assert_eq!(
            FailureReason::classify_message("image foo not found"),
            FailureReason::ImagePullFailed
        );
        assert_eq!(
            FailureReason::classify_message("egress domain not allowed"),
            FailureReason::EgressBlocked
        );
        assert_eq!(
            FailureReason::classify_message("沙箱漂移被拒绝"),
            FailureReason::SandboxDriftRejected
        );
        assert_eq!(
            FailureReason::classify_message("准备沙箱失败"),
            FailureReason::SandboxPrepareFailed
        );
        assert_eq!(
            FailureReason::classify_message("runtime offline"),
            FailureReason::RuntimeOffline
        );
        assert_eq!(
            FailureReason::classify_message("排队超时"),
            FailureReason::QueuedExpired
        );
        assert_eq!(
            FailureReason::classify_message("节点静默超时"),
            FailureReason::IdleTimeout
        );
        assert_eq!(
            FailureReason::classify_message("节点执行超时"),
            FailureReason::WallTimeout
        );
        assert_eq!(
            FailureReason::classify_message(
                "Turn 中止 [CONTEXT_TOO_LONG]: context length exceeded"
            ),
            FailureReason::AgentContextOverflow
        );
        assert_eq!(
            FailureReason::classify_message("Turn 中止 [AUTH_FAILED]: auth failed"),
            FailureReason::AgentProviderError
        );
        assert_eq!(
            FailureReason::classify_message(
                "Turn 中止 [RATE_LIMITED]: rate limited, retry after 1000ms"
            ),
            FailureReason::AgentProviderError
        );
        assert_eq!(
            FailureReason::classify_message(
                "Turn 中止 [PROVIDER_ERROR]: provider error: 403 forbidden"
            ),
            FailureReason::AgentProviderError
        );
        assert_eq!(
            FailureReason::classify_message(
                "Turn 中止 [INVALID_REQUEST]: invalid request: bad param"
            ),
            FailureReason::AgentExecutionFailed
        );
        assert_eq!(
            FailureReason::classify_message("审批驳回"),
            FailureReason::ApprovalRejected
        );
        assert_eq!(
            FailureReason::classify_message("门禁未通过"),
            FailureReason::GateFailed
        );
        assert_eq!(
            FailureReason::classify_message("cancel requested"),
            FailureReason::CancelRequested
        );
        assert_eq!(
            FailureReason::classify_message("completely unrelated error"),
            FailureReason::Unknown
        );
    }
}
