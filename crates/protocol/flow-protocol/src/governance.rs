//! 平台治理、知识库连接器、静态产物预览、通知机器人、MR 交付与共享定时契约。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 工作流静态前端站点预览契约（在产出静态构建产物后自动归档发布）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewContract {
    #[serde(default)]
    pub enabled: bool,
    /// 负责构建静态站点的节点标识；为空时默认检查最终工作区。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// 静态资源相对工作区根目录的路径（例如 `dist` 或 `build`）。
    #[serde(default = "default_preview_source_path")]
    pub source_path: String,
    /// 默认入口文件（例如 `index.html`）。
    #[serde(default = "default_preview_index_file")]
    pub index_file: String,
    /// SPA 路由未命中时是否回退到 `index_file`。
    #[serde(default = "default_true_preview")]
    pub spa_fallback: bool,
}

fn default_preview_source_path() -> String {
    "dist".to_string()
}

fn default_preview_index_file() -> String {
    "index.html".to_string()
}

fn default_true_preview() -> bool {
    true
}

/// 业务域聚合统计明细。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BusinessDomainReportItem {
    pub domain_id: Option<Uuid>,
    pub domain_name: String,
    pub project_count: i64,
    pub total_runs: i64,
    pub succeeded_runs: i64,
    pub failed_runs: i64,
    pub merged_mrs: i64,
    pub total_tokens: i64,
    pub total_cost_usd: f64,
    pub p50_cycle_ms: i64,
    pub p95_cycle_ms: i64,
}

/// 工程交付效能指标（含 P50/P95 周期与 MR 合并统计）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BusinessDeliveryMetrics {
    pub p50_execution_ms: i64,
    pub p95_execution_ms: i64,
    pub merged_mrs: i64,
    pub open_mrs: i64,
    pub closed_issues: i64,
    pub tokens_per_issue: f64,
}

/// 知识库检索命中条目（WeKnora / Obsidian / Notion / 思源 / 飞书 / 本地文档）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeSearchHit {
    pub connector_id: Uuid,
    pub connector_name: String,
    pub provider: String,
    pub title: String,
    pub source_path: String,
    pub snippet: String,
    pub score: f64,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

/// 知识库连接器摘要（凭据永远脱敏）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeConnectorSummary {
    pub id: Uuid,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub owner_user_id: Option<Uuid>,
    pub provider: String,
    pub name: String,
    pub description: String,
    pub base_url: String,
    pub kb_id: String,
    pub enabled: bool,
    pub last_check_status: String,
    pub last_checked_at: Option<DateTime<Utc>>,
}

/// 定时任务参数声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleParameterSpec {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_value: String,
    #[serde(default)]
    pub required: bool,
}

/// 运行级静态预览站点摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunPreviewSummary {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub node_id: String,
    pub source_path: String,
    pub index_file: String,
    pub spa_fallback: bool,
    pub file_count: i32,
    pub total_bytes: i64,
    pub status: String,
    pub dev_proxy_url: Option<String>,
    pub preview_url: String,
}
