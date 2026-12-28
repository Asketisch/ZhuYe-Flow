//! 全 Agent 执行器模型端点配置契约（三级作用域 + 脱敏密钥 + 模型清单拉取）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 模型服务 API 协议类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelApiProtocol {
    /// OpenAI Chat Completions / Responses 兼容协议（`GET {base}/v1/models`）。
    #[default]
    OpenaiCompat,
    /// Anthropic Messages 协议（`GET {base}/v1/models`）。
    Anthropic,
    /// Google Gemini REST 协议（`GET {base}/v1beta/models`）。
    Google,
    /// Ollama 原生协议（`GET {base}/api/tags`）。
    Ollama,
}

impl ModelApiProtocol {
    /// 返回规范化协议字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenaiCompat => "openai_compat",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::Ollama => "ollama",
        }
    }

    /// 解析协议字符串（大小写不敏感）。
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai_compat" | "openai" | "openai-compatible" => Some(Self::OpenaiCompat),
            "anthropic" | "claude" => Some(Self::Anthropic),
            "google" | "gemini" => Some(Self::Google),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }

    /// 映射至上游 `ZhuYe` `ModelRegistry` 的 provider 前缀名。
    pub fn zhuye_provider_prefix(self) -> &'static str {
        match self {
            Self::OpenaiCompat => "openai",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
            Self::Ollama => "ollama",
        }
    }
}

/// 从远端模型服务拉取到的单个模型条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchedModelOption {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// 不含密文与明文密钥的执行器模型端点配置摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutorModelConfigSummary {
    pub id: Uuid,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub executor_id: String,
    pub api_protocol: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_fetched_at: Option<DateTime<Utc>>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 创建或更新某作用域某 Agent 模型端点配置的请求体。
#[derive(Debug, Clone, Deserialize)]
pub struct UpsertExecutorModelConfigReq {
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub executor_id: String,
    #[serde(default)]
    pub api_protocol: Option<String>,
    #[serde(default)]
    pub base_url: String,
    /// 若提供非空值则更新加密密钥；留空或省略时保留既有密钥。
    #[serde(default)]
    pub api_key: Option<String>,
    /// 为 true 时显式清空已保存的 API Key。
    #[serde(default)]
    pub clear_api_key: bool,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// 在线拉取远端模型列表的请求体（支持直测未保存参数或复用已保存 `config_id` 密钥）。
#[derive(Debug, Clone, Deserialize)]
pub struct FetchExecutorModelsReq {
    #[serde(default)]
    pub config_id: Option<Uuid>,
    #[serde(default)]
    pub executor_id: Option<String>,
    #[serde(default)]
    pub api_protocol: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    /// 若为 true 且提供了 `config_id`，拉取成功后同步写入缓存。
    #[serde(default)]
    pub persist: bool,
}

/// 在线拉取远端模型列表的响应体。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchExecutorModelsResp {
    pub protocol: String,
    pub endpoint_url: String,
    pub models: Vec<FetchedModelOption>,
    pub count: usize,
    pub persisted: bool,
}
