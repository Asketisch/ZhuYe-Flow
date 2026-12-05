//! Run AI 质量评估、RSI 自我进化提案与远程执行机（Runners）契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Run 评估单维度评分明细。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunEvalDimension {
    pub key: String,
    pub label: String,
    pub score: f64,
    pub weight: f64,
    #[serde(default)]
    pub findings: Vec<String>,
}

/// Run 评估改进建议（支持一键应用到角色定义/规则/工作流）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEvalRecommendation {
    pub id: String,
    pub target_kind: String,
    pub target_key: String,
    pub title: String,
    pub rationale: String,
    pub patch_preview: String,
    #[serde(default)]
    pub applied: bool,
}

/// 六维度确定性 + 智能混合质量评估报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvaluationReport {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub overall_score: f64,
    pub grade: String,
    pub dimensions: BTreeMap<String, RunEvalDimension>,
    pub deterministic_facts: serde_json::Value,
    pub summary: String,
    pub recommendations: Vec<RunEvalRecommendation>,
    pub evaluated_by: String,
    pub updated_at: DateTime<Utc>,
}

/// 远程执行机探针探测到的运行时条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerRuntimeInfo {
    pub executor_id: String,
    pub available: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub auth_mode: String,
    #[serde(default)]
    pub models: Vec<String>,
}

/// 远程执行机任务契约。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerTaskBrief {
    pub id: Uuid,
    pub runner_id: Uuid,
    pub run_id: Option<Uuid>,
    pub action: String,
    pub status: String,
    pub payload: serde_json::Value,
    pub result: serde_json::Value,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}
