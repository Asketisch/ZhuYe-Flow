#![deny(warnings)]
//! `ZhuYeNativeHarness` 自定义模型端点与配置装配辅助。
//!
//! 解决上游 `Zhuye::builder(model).build()` 仅读取默认内置端点 Env 的限制：
//! 在构造 `Zhuye` 实例后，进一步加载 `$ZHUYE_HOME/config.toml` 模型组配置，
//! 并按 Run 级 `inv.env` 与进程级环境变量（`OPENAI_BASE_URL` / `ANTHROPIC_BASE_URL` /
//! `OLLAMA_HOST`）刷新模型注册池，从而兼容自建 OpenAI 兼容网关、局部测试服务与加密凭据。

use std::collections::BTreeMap;
use std::sync::Arc;

use zhuye::{
    AnthropicClient, AnthropicConfig, CredentialPool, ModelRegistry, OllamaClient, OllamaConfig,
    OpenAIClient, OpenAIConfig, PoolEntry,
};

use crate::HarnessError;

fn lookup_env(inv_env: &BTreeMap<String, String>, key: &str) -> Option<String> {
    inv_env
        .get(key)
        .cloned()
        .or_else(|| std::env::var(key).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 将 `$ZHUYE_HOME/config.toml` 模型组及 `OPENAI_BASE_URL` / `ANTHROPIC_BASE_URL` /
/// `OLLAMA_HOST` 覆盖注册到活跃线程的 `ModelRegistry`。
pub(crate) fn apply_custom_endpoints(
    registry: &ModelRegistry,
    model_spec: &str,
    inv_env: &BTreeMap<String, String>,
) -> Result<(), HarnessError> {
    let trimmed = model_spec.trim();
    if trimmed == "mock" || trimmed.starts_with("mock/") {
        return Ok(());
    }

    if let Ok(cfg) = zhuye_config::load_default_for_runtime() {
        let _ = cfg.apply_to_registry(registry);
    }

    if let Some(base_url) = lookup_env(inv_env, "OPENAI_BASE_URL") {
        let api_key =
            lookup_env(inv_env, "OPENAI_API_KEY").unwrap_or_else(|| "sk-custom-endpoint".into());
        let client = OpenAIClient::new(OpenAIConfig {
            api_key,
            base_url: Some(base_url),
            ..Default::default()
        })
        .map_err(|e| HarnessError::Init(format!("初始化自定义 OpenAI 端点失败: {e}")))?;
        registry.register_pool(
            "openai",
            CredentialPool {
                entries: vec![PoolEntry {
                    client: Arc::new(client),
                    label: "custom-openai".to_string(),
                    weight: 1,
                }],
            },
        );
    }

    if let Some(base_url) = lookup_env(inv_env, "ANTHROPIC_BASE_URL") {
        let api_key =
            lookup_env(inv_env, "ANTHROPIC_API_KEY").unwrap_or_else(|| "sk-ant-custom".into());
        let client = AnthropicClient::new(AnthropicConfig {
            api_key,
            base_url: Some(base_url),
            ..Default::default()
        })
        .map_err(|e| HarnessError::Init(format!("初始化自定义 Anthropic 端点失败: {e}")))?;
        registry.register_pool(
            "anthropic",
            CredentialPool {
                entries: vec![PoolEntry {
                    client: Arc::new(client),
                    label: "custom-anthropic".to_string(),
                    weight: 1,
                }],
            },
        );
    }

    if let Some(host) = inv_env
        .get("OLLAMA_HOST")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let api_key = lookup_env(inv_env, "OLLAMA_API_KEY");
        let client = OllamaClient::new(OllamaConfig {
            base_url: Some(host),
            api_key,
            ..Default::default()
        })
        .map_err(|e| HarnessError::Init(format!("初始化自定义 Ollama 端点失败: {e}")))?;
        registry.register_pool(
            "ollama",
            CredentialPool {
                entries: vec![PoolEntry {
                    client: Arc::new(client),
                    label: "custom-ollama".to_string(),
                    weight: 1,
                }],
            },
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_custom_endpoints_registers_pools_from_inv_env() {
        let reg = ModelRegistry::new();
        let inv_env = BTreeMap::from([
            (
                "OPENAI_BASE_URL".to_string(),
                "http://127.0.0.1:19999/v1".to_string(),
            ),
            ("OPENAI_API_KEY".to_string(), "sk-test".to_string()),
            (
                "ANTHROPIC_BASE_URL".to_string(),
                "http://127.0.0.1:19999/v1".to_string(),
            ),
            ("ANTHROPIC_API_KEY".to_string(), "sk-ant-test".to_string()),
            (
                "OLLAMA_HOST".to_string(),
                "http://127.0.0.1:19999".to_string(),
            ),
        ]);

        apply_custom_endpoints(&reg, "mock/mock-1", &inv_env).unwrap();
        assert!(reg.list().is_empty());

        apply_custom_endpoints(&reg, "openai/fake-gpt-4o", &inv_env).unwrap();
        let providers = reg.list();
        assert!(providers.iter().any(|p| p == "openai"));
        assert!(providers.iter().any(|p| p == "anthropic"));
        assert!(providers.iter().any(|p| p == "ollama"));
        assert!(reg.resolve("openai/fake-gpt-4o").is_some());
        assert!(reg.resolve("anthropic/fake-claude").is_some());
        assert!(reg.resolve("ollama/fake-ollama").is_some());
    }
}
