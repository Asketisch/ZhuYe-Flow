//! P0 协同增强共享契约：审批证据包、分诊隔离队列与结构化澄清卡片。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::gate::GateFinding;

/// 审批证据包中关联的产物摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalEvidenceArtifact {
    pub id: Uuid,
    pub name: String,
    pub relative_path: String,
    pub media_type: String,
    pub size_bytes: i64,
    pub is_html_preview: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_kind: Option<String>,
    pub preview_url: String,
}

/// 审批证据包：将停滞原因、流转去向、门禁依据、交付产物与运行预览聚合为单次查询结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalEvidenceSummary {
    pub approval_id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    pub node_title: String,
    pub run_status: String,
    pub workflow_name: String,
    pub interaction_kind: String,
    pub interaction_phase: String,
    /// 自动生成的停滞说明（上游已完成节点、待核查目标、通过与驳回去向）。
    pub wait_reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upstream_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_on_approve: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_on_reject: Option<String>,
    /// 若节点自循环迭代耗尽转人工，置为 `true` 以便前台呈现专用重试/跳过按钮。
    pub turns_exhausted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gate_findings: Vec<GateFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<ApprovalEvidenceArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_issue_seq: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification_comment_count: Option<usize>,
    #[serde(default)]
    pub has_workspace_diff: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_branch: Option<String>,
}

/// 分诊项处置状态枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageStatus {
    #[default]
    Pending,
    Accepted,
    Declined,
    Snoozed,
    Duplicate,
}

impl TriageStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Snoozed => "snoozed",
            Self::Duplicate => "duplicate",
        }
    }
}

/// 疑似重复工作项候选。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriageDuplicateCandidate {
    pub issue_id: Uuid,
    pub seq_num: i32,
    pub title: String,
    pub status: String,
    pub score: f64,
    pub reason: String,
}

/// 智能分诊建议载荷（仅展示建议与理由，默认不自动改写主工作项）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TriageSuggestion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_priority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_workflow_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_workflow_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub duplicate_candidates: Vec<TriageDuplicateCandidate>,
    /// 置信度（0.0 ~ 1.0）。
    pub confidence: f64,
    /// 总体建议说明。
    pub rationale: String,
}

/// 分诊收件箱列表响应条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriageItemSummary {
    pub issue_id: Uuid,
    pub project_id: Uuid,
    pub seq_num: i32,
    pub title: String,
    pub description: String,
    pub priority: String,
    pub issue_status: String,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub triage_status: String,
    pub source: String,
    pub external_ref: Option<String>,
    pub duplicate_of_issue_id: Option<Uuid>,
    pub snoozed_until: Option<DateTime<Utc>>,
    pub suggestions: TriageSuggestion,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 评论内结构化澄清卡片的单个问题项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredQuestionField {
    pub id: String,
    pub label: String,
    /// 支持 `single_select` / `multi_select` / `text` / `boolean`。
    #[serde(default = "default_question_kind")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

fn default_question_kind() -> String {
    "single_select".to_string()
}

/// 评论表复用的结构化澄清提问卡声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredQuestionSpec {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub allow_other: bool,
    pub questions: Vec<StructuredQuestionField>,
}

/// 结构化澄清答复载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StructuredQuestionAnswer {
    #[serde(default)]
    pub answers: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
