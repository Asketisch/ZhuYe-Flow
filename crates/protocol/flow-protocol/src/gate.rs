//! 结构化门禁决策契约（`GateResult`）。
//!
//! 无论是进程内嵌入的 `ZhuYe` 宿主工具还是外部 Agent CLI 辅助程序，
//! 均通过本结构提交节点结束裁决与分支路由标签。

use serde::{Deserialize, Serialize};

use crate::interaction::InputFieldSpec;

/// 门禁裁决动作。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateDecision {
    /// 通过并沿下游推进。
    #[default]
    Pass,
    /// 不通过，触发返工回退至上游节点。
    Rework,
    /// 终止节点并标记失败。
    Fail,
    /// 挂起等待人工确认或补充输入。
    Human,
}

/// 结构化评审/检查发现项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateFinding {
    /// 严重级别（例如 `error` / `warn` / `info`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
    /// 问题标题。
    pub title: String,
    /// 证据或上下文定位信息。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// Agent 或验证器提交的门禁结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GateResult {
    /// 核心裁决结论。
    pub decision: GateDecision,
    /// 裁决原因说明。
    pub reason: String,
    /// 需要人工确认时的具体操作指引。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_required: Option<String>,
    /// 执行摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// 当 `decision == Rework` 时动态指定要跳转的前置节点（优先于静态 `reject_to`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_to: Option<String>,
    /// 发现项明细（返工时将透传至目标节点上下文）。
    #[serde(default)]
    pub findings: Vec<GateFinding>,
    /// 选择的下游条件路由标签列表。
    #[serde(default)]
    pub route: Vec<String>,
    /// 当 `decision == Human` 时动态要求人类填写的结构化输入字段清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_schema: Vec<InputFieldSpec>,
}
