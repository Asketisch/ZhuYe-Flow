//! AI 对话工作台（Workbench）、执行器模型目录与对话工作区契约。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::TokenUsage;

/// AI 助手权限审批模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantPermissionMode {
    /// 自动执行只读与安全写操作。
    #[default]
    Auto,
    /// 高风险写操作前生成确认提案等待人工批准。
    Confirm,
    /// 仅规划方案与诊断，不落盘修改。
    Plan,
}

/// 对话上下文内 `@` 引用条目（角色 / 技能 / 需求 / 工作流 / 仓库 / 知识库 / 界面元素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantRef {
    pub kind: String,
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// 对话生成过程中的实时工具/代理活动事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantActivityEvent {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<DateTime<Utc>>,
}

/// 对话或工作区关联的交付产物引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantAssetRef {
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<Uuid>,
}

/// 单个执行器可用模型定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutorModelOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
}

/// 扩展执行器目录描述符（兼容 `zhuye` / `mock` 与全部受支持外部 CLI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutorDescriptor {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub description: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub credential_source: String,
    #[serde(default)]
    pub default_effort: String,
    #[serde(default)]
    pub effort_levels: Vec<String>,
    #[serde(default)]
    pub models: Vec<ExecutorModelOption>,
    #[serde(default)]
    pub supports_streaming: bool,
    #[serde(default)]
    pub supports_mcp: bool,
    #[serde(default)]
    pub supports_hooks: bool,
    #[serde(default)]
    pub supports_effort: bool,
    #[serde(default)]
    pub supports_resume: bool,
    #[serde(default)]
    pub supports_readonly: bool,
    #[serde(default)]
    pub supports_tool_policy: bool,
    #[serde(default)]
    pub required_env_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub has_api_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_fetched_at: Option<DateTime<Utc>>,
}

/// 对话流式发起请求。
#[derive(Debug, Clone, Deserialize)]
pub struct AssistantChatRequest {
    #[serde(default)]
    pub session_id: Option<Uuid>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub repository_id: Option<Uuid>,
    #[serde(default)]
    pub base_branch: Option<String>,
    pub message: String,
    #[serde(default)]
    pub executor_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub refs: Vec<AssistantRef>,
    #[serde(default)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// 对话会话输出 DTO。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantSessionSummary {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub executor_id: String,
    pub model: String,
    pub reasoning_effort: String,
    pub permission_mode: String,
    pub workspace_run_id: Option<Uuid>,
    pub usage: TokenUsage,
    pub updated_at: DateTime<Utc>,
}
