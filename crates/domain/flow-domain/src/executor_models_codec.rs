//! 全 Agent 模型端点协议归一化、`/models` 响应解析与运行期环境变量映射。

use std::collections::{BTreeMap, HashSet};

use flow_protocol::{FetchedModelOption, ModelApiProtocol};
use serde_json::Value;

/// 根据执行器 ID 推断默认 API 协议（用户在配置页可随时切换）。
pub fn default_api_protocol_for_executor(executor_id: &str) -> ModelApiProtocol {
    match executor_id.trim().to_ascii_lowercase().as_str() {
        "claude-code" => ModelApiProtocol::Anthropic,
        "gemini-cli" | "antigravity" => ModelApiProtocol::Google,
        _ => ModelApiProtocol::OpenaiCompat,
    }
}

/// 归一化并校验远端模型清单请求 URL。
///
/// - `openai_compat`：末尾已带 `/v1`（或 `/v1beta` 等版本段）时拼 `/models`，否则拼 `/v1/models`；
/// - `anthropic`：末尾已带 `/v1` 时拼 `/models`，否则拼 `/v1/models`；
/// - `google`：末尾已带 `/v1beta` 或 `/v1` 时拼 `/models`，否则拼 `/v1beta/models`；
/// - `ollama`：直接拼 `/api/tags`。
pub fn build_models_list_url(
    protocol: ModelApiProtocol,
    raw_base_url: &str,
) -> Result<String, String> {
    let trimmed = raw_base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("base_url 不能为空".to_string());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("base_url 仅支持 http:// 或 https:// 协议".to_string());
    }
    let url = match protocol {
        ModelApiProtocol::OpenaiCompat => {
            if trimmed.ends_with("/models") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1")
                || trimmed.ends_with("/v1beta")
                || trimmed.ends_with("/v2")
                || trimmed.ends_with("/v4")
            {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1/models")
            }
        }
        ModelApiProtocol::Anthropic => {
            if trimmed.ends_with("/models") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1/models")
            }
        }
        ModelApiProtocol::Google => {
            if trimmed.ends_with("/models") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1beta/models")
            }
        }
        ModelApiProtocol::Ollama => {
            if trimmed.ends_with("/api/tags") {
                trimmed.to_string()
            } else {
                format!("{trimmed}/api/tags")
            }
        }
    };
    Ok(url)
}

/// 解析各协议模型清单 JSON 响应为统一去重的 [`FetchedModelOption`] 列表。
pub fn parse_models_list_response(
    protocol: ModelApiProtocol,
    body: &str,
) -> Result<Vec<FetchedModelOption>, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|e| format!("模型清单响应不是有效 JSON: {e}"))?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |raw_id: &str, raw_label: Option<&str>| {
        let id = raw_id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            return;
        }
        let label = raw_label
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != id)
            .map(ToString::to_string);
        out.push(FetchedModelOption {
            id: id.to_string(),
            label,
        });
    };

    match protocol {
        ModelApiProtocol::OpenaiCompat | ModelApiProtocol::Anthropic => {
            if let Some(arr) = value.get("data").and_then(Value::as_array) {
                for item in arr {
                    if let Some(id) = item.get("id").and_then(Value::as_str) {
                        let lbl = item
                            .get("display_name")
                            .or_else(|| item.get("name"))
                            .and_then(Value::as_str);
                        push(id, lbl);
                    }
                }
            } else if let Some(arr) = value.get("models").and_then(Value::as_array) {
                // 兼容部分中转站使用 `models` 数组包裹字符串或对象
                for item in arr {
                    if let Some(s) = item.as_str() {
                        push(s, None);
                    } else if let Some(id) = item
                        .get("id")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                    {
                        let lbl = item.get("display_name").and_then(Value::as_str);
                        push(id, lbl);
                    }
                }
            } else {
                return Err("响应 JSON 缺少 `data` 数组".to_string());
            }
        }
        ModelApiProtocol::Google => {
            let arr = value
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| "Google 模型清单响应缺少 `models` 数组".to_string())?;
            for item in arr {
                if let Some(raw_name) = item.get("name").and_then(Value::as_str) {
                    let bare = raw_name.strip_prefix("models/").unwrap_or(raw_name);
                    let lbl = item.get("displayName").and_then(Value::as_str);
                    push(bare, lbl);
                }
            }
        }
        ModelApiProtocol::Ollama => {
            let arr = value
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| "Ollama 模型清单响应缺少 `models` 数组".to_string())?;
            for item in arr {
                if let Some(name) = item
                    .get("name")
                    .or_else(|| item.get("model"))
                    .and_then(Value::as_str)
                {
                    push(name, None);
                }
            }
        }
    }

    Ok(out)
}

/// 将执行器模型端点配置映射为运行期标准环境变量，注入 `env`。
///
/// 同时写入 `ZHUYE_FLOW_ACTIVE_PROTOCOL` / `ZHUYE_FLOW_MODEL_*` / `ZHUYE_FLOW_DEFAULT_MODEL`
/// 通用键，便于原生引擎自动补齐 provider 前缀以及自定义 CLI / ACP 统一读取。
pub fn inject_executor_config_env(
    executor_id: &str,
    protocol: ModelApiProtocol,
    base_url: &str,
    api_key: Option<&str>,
    default_model: &str,
    env: &mut BTreeMap<String, String>,
) {
    let url = base_url.trim();
    let key = api_key.map(str::trim).filter(|s| !s.is_empty());
    let def_model = default_model.trim();
    let exec_norm = executor_id.trim().to_ascii_lowercase();

    // 写入通用标准键供原生引擎及自定义 CLI / ACP 使用
    env.insert(
        "ZHUYE_FLOW_ACTIVE_PROTOCOL".to_string(),
        protocol.as_str().to_string(),
    );
    env.insert(
        "ZHUYE_FLOW_MODEL_PROTOCOL".to_string(),
        protocol.as_str().to_string(),
    );
    if !url.is_empty() {
        env.insert("ZHUYE_FLOW_MODEL_BASE_URL".to_string(), url.to_string());
    }
    if let Some(k) = key {
        env.insert("ZHUYE_FLOW_MODEL_API_KEY".to_string(), k.to_string());
    }
    if !def_model.is_empty() && def_model != "default" {
        env.insert(
            "ZHUYE_FLOW_DEFAULT_MODEL".to_string(),
            def_model.to_string(),
        );
    }

    // 写入协议标准环境变量（覆盖 ZhuYe 原生引擎及大部分兼容 CLI）
    match protocol {
        ModelApiProtocol::OpenaiCompat => {
            if !url.is_empty() {
                env.insert("OPENAI_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("OPENAI_API_KEY".to_string(), k.to_string());
            }
        }
        ModelApiProtocol::Anthropic => {
            if !url.is_empty() {
                env.insert("ANTHROPIC_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("ANTHROPIC_API_KEY".to_string(), k.to_string());
            }
        }
        ModelApiProtocol::Google => {
            if !url.is_empty() {
                env.insert("GEMINI_BASE_URL".to_string(), url.to_string());
                env.insert("GOOGLE_GEMINI_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("GEMINI_API_KEY".to_string(), k.to_string());
            }
        }
        ModelApiProtocol::Ollama => {
            if !url.is_empty() {
                env.insert("OLLAMA_HOST".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("OLLAMA_API_KEY".to_string(), k.to_string());
            }
        }
    }

    // 针对特定外部 CLI 追加厂商专属环境变量别名
    match exec_norm.as_str() {
        "deepseek" => {
            if !url.is_empty() {
                env.insert("DEEPSEEK_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("DEEPSEEK_API_KEY".to_string(), k.to_string());
            }
        }
        "kimi-code" => {
            if !url.is_empty() {
                env.insert("MOONSHOT_BASE_URL".to_string(), url.to_string());
                env.insert("KIMI_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("MOONSHOT_API_KEY".to_string(), k.to_string());
                env.insert("KIMI_API_KEY".to_string(), k.to_string());
            }
        }
        "codebuddy" => {
            if !url.is_empty() {
                env.insert("CODEBUDDY_BASE_URL".to_string(), url.to_string());
            }
            if let Some(k) = key {
                env.insert("CODEBUDDY_API_KEY".to_string(), k.to_string());
            }
        }
        "cursor" => {
            if let Some(k) = key {
                env.insert("CURSOR_API_KEY".to_string(), k.to_string());
            }
        }
        "zcode" => {
            if let Some(k) = key {
                env.insert("ZCODE_API_KEY".to_string(), k.to_string());
            }
        }
        _ => {}
    }
}

/// 清理并去重自定义模型 ID 列表。
pub fn normalize_model_ids(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_models_urls_for_all_protocols() {
        assert_eq!(
            build_models_list_url(ModelApiProtocol::OpenaiCompat, "https://api.openai.com")
                .unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            build_models_list_url(ModelApiProtocol::OpenaiCompat, "https://gw.example.com/v1/")
                .unwrap(),
            "https://gw.example.com/v1/models"
        );
        assert_eq!(
            build_models_list_url(
                ModelApiProtocol::OpenaiCompat,
                "https://gw.example.com/api/v1"
            )
            .unwrap(),
            "https://gw.example.com/api/v1/models"
        );
        assert_eq!(
            build_models_list_url(ModelApiProtocol::Anthropic, "https://api.anthropic.com")
                .unwrap(),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            build_models_list_url(
                ModelApiProtocol::Google,
                "https://generativelanguage.googleapis.com"
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        assert_eq!(
            build_models_list_url(ModelApiProtocol::Ollama, "http://127.0.0.1:11434/").unwrap(),
            "http://127.0.0.1:11434/api/tags"
        );
        assert!(build_models_list_url(ModelApiProtocol::OpenaiCompat, "ftp://x").is_err());
    }

    #[test]
    fn parses_models_responses_and_deduplicates() {
        let oa = r#"{"data":[{"id":"gpt-5.2"},{"id":"gpt-5.2"},{"id":"deepseek-chat","display_name":"DeepSeek Chat"}]}"#;
        let parsed = parse_models_list_response(ModelApiProtocol::OpenaiCompat, oa).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "gpt-5.2");
        assert_eq!(parsed[1].label.as_deref(), Some("DeepSeek Chat"));

        let gg = r#"{"models":[{"name":"models/gemini-2.5-pro","displayName":"Gemini 2.5 Pro"}]}"#;
        let g_parsed = parse_models_list_response(ModelApiProtocol::Google, gg).unwrap();
        assert_eq!(g_parsed[0].id, "gemini-2.5-pro");
        assert_eq!(g_parsed[0].label.as_deref(), Some("Gemini 2.5 Pro"));

        let ol = r#"{"models":[{"name":"qwen3:8b"},{"model":"llama3.2"}]}"#;
        let o_parsed = parse_models_list_response(ModelApiProtocol::Ollama, ol).unwrap();
        assert_eq!(o_parsed.len(), 2);
        assert_eq!(o_parsed[1].id, "llama3.2");
    }

    #[test]
    fn injects_env_aliases_for_specific_and_generic_executors() {
        let mut env = BTreeMap::new();
        inject_executor_config_env(
            "deepseek",
            ModelApiProtocol::OpenaiCompat,
            "https://api.deepseek.com/v1",
            Some("sk-ds-123"),
            "deepseek-reasoner",
            &mut env,
        );
        assert_eq!(env["OPENAI_BASE_URL"], "https://api.deepseek.com/v1");
        assert_eq!(env["OPENAI_API_KEY"], "sk-ds-123");
        assert_eq!(env["DEEPSEEK_BASE_URL"], "https://api.deepseek.com/v1");
        assert_eq!(env["DEEPSEEK_API_KEY"], "sk-ds-123");
        assert_eq!(env["ZHUYE_FLOW_ACTIVE_PROTOCOL"], "openai_compat");
        assert_eq!(env["ZHUYE_FLOW_DEFAULT_MODEL"], "deepseek-reasoner");

        let mut env2 = BTreeMap::new();
        inject_executor_config_env(
            "kimi-code",
            ModelApiProtocol::OpenaiCompat,
            "https://api.moonshot.cn/v1",
            Some("sk-kimi"),
            "",
            &mut env2,
        );
        assert_eq!(env2["MOONSHOT_API_KEY"], "sk-kimi");
        assert_eq!(env2["KIMI_BASE_URL"], "https://api.moonshot.cn/v1");
        assert!(!env2.contains_key("ZHUYE_FLOW_DEFAULT_MODEL"));
    }
}
