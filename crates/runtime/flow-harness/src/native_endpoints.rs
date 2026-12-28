#![deny(warnings)]
//! `ZhuYeNativeHarness` 模型注册池与自定义端点装配辅助。
//!
//! 通过 `ZhuyeBuilder::with_model_registry(...)` 在 `build()` 前即完成模型池装配：
//! 优先合并 `$ZHUYE_HOME/config.toml` 配置、Run 级 Vault 注入的 `inv.env`
//! 以及进程级环境变量（`OPENAI_*` / `ANTHROPIC_*` / `GEMINI_*` / `GOOGLE_*` / `OLLAMA_*`），
//! 彻底解决凭据仅存在于 Run Vault 而非 Worker 进程环境时 `Zhuye::builder().build()`
//! 提前报 `NoProvider` 的问题。

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use zhuye::{
    AnthropicClient, AnthropicConfig, CredentialPool, GoogleClient, GoogleConfig, ModelRegistry,
    OllamaClient, OllamaConfig, OpenAIClient, OpenAIConfig, PoolEntry, SharedModelRegistry,
    providers::MockClient,
};

use crate::HarnessError;

fn trim_nonempty(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn lookup_inv_only(inv_env: &BTreeMap<String, String>, key: &str) -> Option<String> {
    trim_nonempty(inv_env.get(key).cloned())
}

fn lookup_env(inv_env: &BTreeMap<String, String>, key: &str) -> Option<String> {
    lookup_inv_only(inv_env, key).or_else(|| trim_nonempty(std::env::var(key).ok()))
}

fn is_mock_model(model_spec: &str, inv_env: &BTreeMap<String, String>) -> bool {
    if let Some(p) = lookup_env(inv_env, "ZHUYE_PROVIDER") {
        let lower = p.to_ascii_lowercase();
        if lower == "mock" || lower == "fake" {
            return true;
        }
    }
    for candidate in [
        Some(model_spec.trim().to_string()),
        lookup_env(inv_env, "ZHUYE_MODEL"),
    ]
    .into_iter()
    .flatten()
    {
        if candidate == "mock" || candidate.starts_with("mock/") {
            return true;
        }
    }
    false
}

/// 若模型名不含 `provider/` 前缀且非 `mock`，则按 `ZHUYE_FLOW_ACTIVE_PROTOCOL` 自动补齐前缀，
/// 避免 `ModelRegistry::resolve` 因缺失 `/` 前缀无法命中已配置的自定义端点客户端。
pub(crate) fn normalize_native_model_spec(
    raw_model: &str,
    inv_env: &BTreeMap<String, String>,
) -> String {
    let trimmed = raw_model.trim();
    if trimmed.is_empty()
        || trimmed == "mock"
        || trimmed.starts_with("mock/")
        || trimmed.contains('/')
    {
        return trimmed.to_string();
    }
    if let Some(proto_raw) = lookup_inv_only(inv_env, "ZHUYE_FLOW_ACTIVE_PROTOCOL")
        && let Some(proto) = flow_protocol::ModelApiProtocol::parse_str(&proto_raw)
    {
        return format!("{}/{}", proto.zhuye_provider_prefix(), trimmed);
    }
    trimmed.to_string()
}

/// 基于 `$ZHUYE_HOME/config.toml`、Run 级 `inv.env`（Vault 注入）与进程级环境变量
/// 构造 `SharedModelRegistry`，供 `Zhuye::builder(...).with_model_registry(...)` 使用。
pub(crate) fn build_native_registry(
    model_spec: &str,
    inv_env: &BTreeMap<String, String>,
) -> Result<SharedModelRegistry, HarnessError> {
    let registry = Arc::new(ModelRegistry::new());
    if let Ok(cfg) = zhuye_config::load_default_for_runtime() {
        let _ = cfg.apply_to_registry(&registry);
    }

    let existing: HashSet<String> = registry.list().into_iter().collect();

    if is_mock_model(model_spec, inv_env) && !existing.contains("mock") {
        registry.register_pool(
            "mock",
            CredentialPool {
                entries: vec![PoolEntry {
                    client: Arc::new(MockClient::from_env()),
                    label: "default".to_string(),
                    weight: 1,
                }],
            },
        );
    }

    // 若 config.toml 已配置多凭据池且 Run Vault 未显式覆写，则保留原多凭据池以支撑冷却 Failover（修复 GAP-3）。
    let has_multi_pool = |name: &str| registry.all_clients(name).len() > 1;

    // OpenAI：inv.env 显式提供 key/base_url 时覆盖配置；否则仅在未构成多凭据池时按进程 env 补齐。
    let inv_openai_key = lookup_inv_only(inv_env, "OPENAI_API_KEY");
    let inv_openai_url = lookup_inv_only(inv_env, "OPENAI_BASE_URL");
    let proc_openai_url = trim_nonempty(std::env::var("OPENAI_BASE_URL").ok());
    let inv_openai_override = inv_openai_key.is_some() || inv_openai_url.is_some();
    if inv_openai_override
        || (!has_multi_pool("openai")
            && (proc_openai_url.is_some()
                || (!existing.contains("openai")
                    && lookup_env(inv_env, "OPENAI_API_KEY").is_some())))
    {
        let base_url = inv_openai_url.or(proc_openai_url);
        if let Some(api_key) = lookup_env(inv_env, "OPENAI_API_KEY")
            .or_else(|| base_url.as_ref().map(|_| "sk-custom-endpoint".to_string()))
        {
            let client = OpenAIClient::new(OpenAIConfig {
                api_key,
                base_url,
                ..Default::default()
            })
            .map_err(|e| HarnessError::Init(format!("初始化 OpenAI 客户端失败: {e}")))?;
            registry.register_pool(
                "openai",
                CredentialPool {
                    entries: vec![PoolEntry {
                        client: Arc::new(client),
                        label: "flow-openai".to_string(),
                        weight: 1,
                    }],
                },
            );
        }
    }

    // Anthropic：同 OpenAI，支持仅凭 Vault 注入初始化并保留 config.toml 多凭据池。
    let inv_ant_key = lookup_inv_only(inv_env, "ANTHROPIC_API_KEY");
    let inv_ant_url = lookup_inv_only(inv_env, "ANTHROPIC_BASE_URL");
    let proc_ant_url = trim_nonempty(std::env::var("ANTHROPIC_BASE_URL").ok());
    let inv_ant_override = inv_ant_key.is_some() || inv_ant_url.is_some();
    if inv_ant_override
        || (!has_multi_pool("anthropic")
            && (proc_ant_url.is_some()
                || (!existing.contains("anthropic")
                    && lookup_env(inv_env, "ANTHROPIC_API_KEY").is_some())))
    {
        let base_url = inv_ant_url.or(proc_ant_url);
        if let Some(api_key) = lookup_env(inv_env, "ANTHROPIC_API_KEY")
            .or_else(|| base_url.as_ref().map(|_| "sk-ant-custom".to_string()))
        {
            let client = AnthropicClient::new(AnthropicConfig {
                api_key,
                base_url,
                ..Default::default()
            })
            .map_err(|e| HarnessError::Init(format!("初始化 Anthropic 客户端失败: {e}")))?;
            registry.register_pool(
                "anthropic",
                CredentialPool {
                    entries: vec![PoolEntry {
                        client: Arc::new(client),
                        label: "flow-anthropic".to_string(),
                        weight: 1,
                    }],
                },
            );
        }
    }

    // Google / Gemini：支持 GEMINI_API_KEY / GOOGLE_API_KEY 与可选 GEMINI_BASE_URL，保留多凭据池。
    let inv_google_key = lookup_inv_only(inv_env, "GEMINI_API_KEY")
        .or_else(|| lookup_inv_only(inv_env, "GOOGLE_API_KEY"));
    let inv_google_url = lookup_inv_only(inv_env, "GEMINI_BASE_URL");
    let proc_google_url = trim_nonempty(std::env::var("GEMINI_BASE_URL").ok());
    let resolved_google_key =
        lookup_env(inv_env, "GEMINI_API_KEY").or_else(|| lookup_env(inv_env, "GOOGLE_API_KEY"));
    let inv_google_override = inv_google_key.is_some() || inv_google_url.is_some();
    if inv_google_override
        || (!has_multi_pool("google")
            && (proc_google_url.is_some()
                || (!existing.contains("google") && resolved_google_key.is_some())))
    {
        let base_url = inv_google_url.or(proc_google_url);
        if let Some(api_key) = resolved_google_key.or_else(|| {
            base_url
                .as_ref()
                .map(|_| "gemini-custom-endpoint".to_string())
        }) {
            let client = GoogleClient::new(GoogleConfig {
                api_key,
                base_url,
                ..Default::default()
            })
            .map_err(|e| HarnessError::Init(format!("初始化 Google/Gemini 客户端失败: {e}")))?;
            registry.register_pool(
                "google",
                CredentialPool {
                    entries: vec![PoolEntry {
                        client: Arc::new(client),
                        label: "flow-google".to_string(),
                        weight: 1,
                    }],
                },
            );
        }
    }

    // Ollama：支持 OLLAMA_HOST 与 OLLAMA_API_KEY，保留多凭据池。
    let inv_ollama_host = lookup_inv_only(inv_env, "OLLAMA_HOST");
    let inv_ollama_key = lookup_inv_only(inv_env, "OLLAMA_API_KEY");
    let resolved_ollama_host = lookup_env(inv_env, "OLLAMA_HOST");
    let resolved_ollama_key = lookup_env(inv_env, "OLLAMA_API_KEY");
    let inv_ollama_override = inv_ollama_host.is_some() || inv_ollama_key.is_some();
    if inv_ollama_override
        || (!has_multi_pool("ollama")
            && !existing.contains("ollama")
            && (resolved_ollama_host.is_some() || resolved_ollama_key.is_some()))
    {
        let client = OllamaClient::new(OllamaConfig {
            base_url: resolved_ollama_host,
            api_key: resolved_ollama_key,
            ..Default::default()
        })
        .map_err(|e| HarnessError::Init(format!("初始化 Ollama 客户端失败: {e}")))?;
        registry.register_pool(
            "ollama",
            CredentialPool {
                entries: vec![PoolEntry {
                    client: Arc::new(client),
                    label: "flow-ollama".to_string(),
                    weight: 1,
                }],
            },
        );
    }

    if registry.list().is_empty() {
        return Err(HarnessError::Init(
            "未配置任何可用模型凭据或 Provider（请通过 Vault 注入 OPENAI_API_KEY / ANTHROPIC_API_KEY / GEMINI_API_KEY / OLLAMA_HOST，或显式使用 mock 模型）".to_string(),
        ));
    }

    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_native_registry_registers_vault_only_keys_without_base_url() {
        let inv_env = BTreeMap::from([
            ("OPENAI_API_KEY".to_string(), "sk-vault-only".to_string()),
            (
                "ANTHROPIC_API_KEY".to_string(),
                "sk-ant-vault-only".to_string(),
            ),
            ("GEMINI_API_KEY".to_string(), "AIza-vault-only".to_string()),
            (
                "OLLAMA_HOST".to_string(),
                "http://127.0.0.1:19999".to_string(),
            ),
        ]);

        let reg = build_native_registry("openai/gpt-4o", &inv_env).unwrap();
        let providers = reg.list();
        assert!(providers.iter().any(|p| p == "openai"));
        assert!(providers.iter().any(|p| p == "anthropic"));
        assert!(providers.iter().any(|p| p == "google"));
        assert!(providers.iter().any(|p| p == "ollama"));
        assert!(reg.resolve("openai/gpt-4o").is_some());
        assert!(reg.resolve("anthropic/claude-sonnet-4-6").is_some());
        assert!(reg.resolve("google/gemini-2.5-pro").is_some());
        assert!(reg.resolve("ollama/qwen3").is_some());
    }

    #[test]
    fn build_native_registry_supports_mock_without_any_api_keys() {
        let reg = build_native_registry("mock/mock-1", &BTreeMap::new()).unwrap();
        assert!(reg.resolve("mock/mock-1").is_some());
    }

    #[test]
    fn build_native_registry_supports_custom_base_urls() {
        let inv_env = BTreeMap::from([
            (
                "OPENAI_BASE_URL".to_string(),
                "http://127.0.0.1:19999/v1".to_string(),
            ),
            (
                "ANTHROPIC_BASE_URL".to_string(),
                "http://127.0.0.1:19999/v1".to_string(),
            ),
        ]);
        let reg = build_native_registry("openai/fake-gpt-4o", &inv_env).unwrap();
        assert!(reg.resolve("openai/fake-gpt-4o").is_some());
        assert!(reg.resolve("anthropic/fake-claude").is_some());
    }

    #[test]
    fn normalize_native_model_spec_prepends_protocol_prefix() {
        let oa = BTreeMap::from([(
            "ZHUYE_FLOW_ACTIVE_PROTOCOL".to_string(),
            "openai_compat".to_string(),
        )]);
        assert_eq!(
            normalize_native_model_spec("deepseek-chat", &oa),
            "openai/deepseek-chat"
        );
        assert_eq!(
            normalize_native_model_spec("anthropic/claude-sonnet-4-6", &oa),
            "anthropic/claude-sonnet-4-6"
        );
        assert_eq!(normalize_native_model_spec("mock", &oa), "mock");

        let gg = BTreeMap::from([(
            "ZHUYE_FLOW_ACTIVE_PROTOCOL".to_string(),
            "google".to_string(),
        )]);
        assert_eq!(
            normalize_native_model_spec("gemini-2.5-pro", &gg),
            "google/gemini-2.5-pro"
        );

        let ol = BTreeMap::from([(
            "ZHUYE_FLOW_ACTIVE_PROTOCOL".to_string(),
            "ollama".to_string(),
        )]);
        assert_eq!(
            normalize_native_model_spec("qwen3:8b", &ol),
            "ollama/qwen3:8b"
        );
    }

    #[test]
    fn has_multi_pool_helper_preserves_registered_multi_entry_pool() {
        let reg = ModelRegistry::new();
        let make = |k: &str| {
            Arc::new(
                OpenAIClient::new(OpenAIConfig {
                    api_key: k.to_string(),
                    base_url: Some("http://127.0.0.1:19999/v1".to_string()),
                    ..Default::default()
                })
                .unwrap(),
            ) as Arc<dyn zhuye::ModelClient>
        };
        reg.register_pool(
            "openai",
            CredentialPool {
                entries: vec![
                    PoolEntry {
                        client: make("k1"),
                        label: "a".into(),
                        weight: 1,
                    },
                    PoolEntry {
                        client: make("k2"),
                        label: "b".into(),
                        weight: 1,
                    },
                ],
            },
        );
        assert!(reg.all_clients("openai").len() > 1);
    }
}
