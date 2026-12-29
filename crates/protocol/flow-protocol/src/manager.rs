//! 工作流级管理 Agent 配置、双态节点汇报缓存条目与结构化决策契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::interaction::{InputFieldSpec, WorkspaceJumpPolicy};

fn default_true() -> bool {
    true
}

fn default_max_interventions() -> u32 {
    3
}

fn default_fail_policy() -> String {
    "fail".to_string()
}

fn default_entry_log_chars() -> usize {
    4000
}

fn default_inline_cache_chars() -> usize {
    24_000
}

/// 工作流级管理 Agent 监督配置（声明在 `WorkflowIr.manager` 中）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowManagerSpec {
    /// 是否启用管理 Agent 与节点汇报日志缓存。
    #[serde(default)]
    pub enabled: bool,
    /// 可选引用的 Agent 角色键名（冻结在快照中）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_ref: Option<String>,
    /// 指定执行 Harness（缺省取角色默认或 `zhuye`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// 指定模型标识（缺省取角色默认或全局默认）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 指定思考强度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// 自定义管理 Agent 系统提示词（支持 Jinja2 严格模式渲染）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// 是否默认以只读权限运行（默认 `true`，仅分析汇报并下达决策，不直接改业务文件）。
    #[serde(default = "default_true")]
    pub readonly: bool,
    /// 节点重试/自纠错耗尽且无静态 `OnFailure` 边时是否激活管理 Agent（默认 `true`）。
    #[serde(default = "default_true")]
    pub on_node_failure: bool,
    /// 工作流主流程结束后是否激活管理 Agent 进行全量日志复盘（默认 `true`）。
    #[serde(default = "default_true")]
    pub on_workflow_complete: bool,
    /// 工作流结束阶段是否允许管理 Agent 指令返工回跳（默认 `false`）。
    #[serde(default)]
    pub allow_completion_rework: bool,
    /// 单次 Run 中管理 Agent 故障介入次数上限（默认 `3`）。
    #[serde(default = "default_max_interventions")]
    pub max_interventions: u32,
    /// 单次管理 Agent 调用超时秒数（缺省 `300` 秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// 故障介入预算耗尽后的兜底动作：`fail`（默认）或 `human`。
    #[serde(default = "default_fail_policy")]
    pub on_exhausted: String,
    /// 管理 Agent 本身执行失败/超时时的兜底动作：`fail`（默认）/ `human` / `ignore`。
    #[serde(default = "default_fail_policy")]
    pub on_manager_error: String,
    /// 允许在终态自动触发的下游工作流 key 白名单（空表示允许同项目任意工作流）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_next_workflows: Vec<String>,
    /// 单节点日志摘录最大字符数（默认 `4000`）。
    #[serde(default = "default_entry_log_chars")]
    pub max_entry_log_chars: usize,
    /// 内联进 Prompt 的历史缓存日志最大字符数（默认 `24000`）。
    #[serde(default = "default_inline_cache_chars")]
    pub max_inline_cache_chars: usize,
}

impl Default for WorkflowManagerSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            role_ref: None,
            harness: None,
            model: None,
            effort: None,
            prompt: None,
            readonly: true,
            on_node_failure: true,
            on_workflow_complete: true,
            allow_completion_rework: false,
            max_interventions: default_max_interventions(),
            timeout_secs: None,
            on_exhausted: default_fail_policy(),
            on_manager_error: default_fail_policy(),
            allowed_next_workflows: Vec::new(),
            max_entry_log_chars: default_entry_log_chars(),
            max_inline_cache_chars: default_inline_cache_chars(),
        }
    }
}

/// 节点结束汇报双态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeReportStatus {
    /// 节点运行正常（含条件跳过），仅追加缓存，不激活管理 Agent。
    Ok,
    /// 节点运行失败。
    Failed,
}

impl NodeReportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

/// 单条节点结束汇报缓存记录（追加写入 `node_reports.jsonl`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeReportEntry {
    /// Run 内汇报单调序号（从 1 开始）。
    pub seq: u64,
    /// 节点 ID。
    pub node_id: String,
    /// 节点展示名称。
    pub title: String,
    /// 节点类型标识（例如 `task:shell` / `agent` / `approval` / `sub_flow` / `join`）。
    pub kind: String,
    /// 节点执行 attempt 编号。
    pub attempt: i32,
    /// 节点累计返工次数。
    pub rework_count: i32,
    /// 双态汇报结论：`ok` 或 `failed`。
    pub status: NodeReportStatus,
    /// 原始节点运行状态（如 `succeeded` / `skipped` / `failed`）。
    pub node_status: String,
    /// 可选：已由何种机制处置（例如 `on_failure_edge` / `manual_pass` / `manager_retry_node`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handled_by: Option<String>,
    /// 节点执行耗时（毫秒）。
    pub duration_ms: u64,
    /// 单行摘要（已脱敏）。
    pub summary: String,
    /// 关键输出字段摘录（已脱敏截断）。
    #[serde(default)]
    pub outputs_digest: BTreeMap<String, serde_json::Value>,
    /// 本节点产出的产物名列表。
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// 截断脱敏后的节点日志摘录。
    #[serde(default)]
    pub log_excerpt: String,
    /// 失败错误信息（仅失败时有值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 汇报记录生成时间。
    pub recorded_at: DateTime<Utc>,
}

/// 管理 Agent 激活触发点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagerTrigger {
    /// 节点重试/自纠错耗尽且无静态 `OnFailure` 边时触发。
    NodeFailed,
    /// 工作流 DAG 主流程全部正常结束后触发。
    WorkflowCompleted,
}

impl ManagerTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NodeFailed => "node_failed",
            Self::WorkflowCompleted => "workflow_completed",
        }
    }
}

/// 管理 Agent 下一步决策动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagerDecisionAction {
    /// 原地重试失败节点（可附带 `guidance` 与 `variables_patch`）。
    RetryNode,
    /// 回跳至合法拓扑前置节点（可附带 `guidance` / `variables_patch` / `workspace_policy`）。
    JumpTo,
    /// 放行/跳过非阻塞失败节点并推进下游。
    PassNode,
    /// 挂起等待人工审批或结构化输入。
    AskHuman,
    /// 判定不可恢复，终止当前 Run 为 `Failed`。
    FailRun,
    /// 确认当前工作流完成并输出终态总结与下一步建议。
    Complete,
    /// 完成当前工作流并触发指定下游工作流。
    TriggerWorkflow,
    /// 检测到能力缺口，触发独立造工具工作流。
    RequestToolForge,
}

impl ManagerDecisionAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RetryNode => "retry_node",
            Self::JumpTo => "jump_to",
            Self::PassNode => "pass_node",
            Self::AskHuman => "ask_human",
            Self::FailRun => "fail_run",
            Self::Complete => "complete",
            Self::TriggerWorkflow => "trigger_workflow",
            Self::RequestToolForge => "request_tool_forge",
        }
    }
}

/// 管理 Agent 提交的结构化决策载荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManagerDecision {
    /// 核心决策动作。
    pub action: ManagerDecisionAction,
    /// 做出该决策的简要理由。
    pub reason: String,
    /// 根因诊断或终态复盘总结（Markdown）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// 目标节点 ID（用于 `retry_node` / `jump_to` / `pass_node` / `ask_human` / `request_tool_forge`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node_id: Option<String>,
    /// 注入给目标节点执行的修复引导文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
    /// 合并写入 Run 全局变量的补丁。
    #[serde(default)]
    pub variables_patch: BTreeMap<String, serde_json::Value>,
    /// `pass_node` 时可选指定激活的下游路由标签。
    #[serde(default)]
    pub route: Vec<String>,
    /// `jump_to` 时的工作区处理策略（默认保留工作区）。
    #[serde(default)]
    pub workspace_policy: WorkspaceJumpPolicy,
    /// `ask_human` 时展示给人工的操作指引。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_required: Option<String>,
    /// `ask_human` 时要求人工填写的可选结构化表单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_schema: Vec<InputFieldSpec>,
    /// `trigger_workflow` 时目标下游工作流 key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_workflow_key: Option<String>,
    /// `trigger_workflow` 时传递的输入参数。
    #[serde(default)]
    pub next_workflow_inputs: BTreeMap<String, serde_json::Value>,
    /// `trigger_workflow` 时是否挂起当前 Run 等待下游子流完成后唤醒续跑。
    #[serde(default)]
    pub wait_and_resume: bool,
    /// 推荐给人类或后续流程的下一步行动清单。
    #[serde(default)]
    pub next_steps: Vec<String>,
    /// `request_tool_forge` 时附带的结构化能力扩展需求载荷。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_request: Option<crate::toolhub::CapabilityRequestPayload>,
}

/// 供 API/前端消费的管理 Agent 介入记录 DTO。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManagerInterventionSummary {
    pub id: Uuid,
    pub run_id: Uuid,
    pub seq: i32,
    pub trigger_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_node_attempt: Option<i32>,
    pub status: String,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_cache_uri: Option<String>,
    pub cached_report_count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_json: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggered_run_id: Option<Uuid>,
    pub usage: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}
