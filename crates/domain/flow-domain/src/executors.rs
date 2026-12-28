//! 执行器（Harness）目录与全球主流编码模型清单。

use flow_protocol::{ExecutorDescriptor, ExecutorModelOption};

fn effort_standard() -> Vec<String> {
    vec!["low".to_string(), "medium".to_string(), "high".to_string()]
}

fn effort_extended() -> Vec<String> {
    vec![
        "low".to_string(),
        "medium".to_string(),
        "high".to_string(),
        "xhigh".to_string(),
        "max".to_string(),
        "ultra".to_string(),
    ]
}

fn opt(id: &str, label: &str, is_default: bool, efforts: Vec<String>) -> ExecutorModelOption {
    ExecutorModelOption {
        id: id.to_string(),
        label: label.to_string(),
        reasoning_efforts: efforts,
        is_default,
    }
}

struct CliCaps {
    supports_effort: bool,
    supports_resume: bool,
    supports_readonly: bool,
    required_env_keys: &'static [&'static str],
}

/// 返回平台全部受支持执行器目录（含原生 `zhuye`、`mock` 与 12 种主流外部 CLI / ACP）。
pub fn builtin_executor_catalog() -> Vec<ExecutorDescriptor> {
    vec![
        ExecutorDescriptor {
            id: "zhuye".to_string(),
            kind: "native".to_string(),
            display_name: "ZhuYe 原生引擎".to_string(),
            description:
                "进程内原生多代理引擎，零外部 CLI 开销，直连 MCP、PlanMode 只读拦截与门禁。"
                    .to_string(),
            builtin: true,
            configured: true,
            credential_source: "platform_native".to_string(),
            default_effort: "medium".to_string(),
            effort_levels: effort_extended(),
            models: vec![
                opt("default", "默认推理模型", true, effort_extended()),
                opt(
                    "deepseek-reasoner",
                    "DeepSeek Reasoner",
                    false,
                    effort_extended(),
                ),
                opt(
                    "claude-sonnet-4-6",
                    "Claude Sonnet 4.6",
                    false,
                    effort_extended(),
                ),
                opt("gpt-5.2", "GPT-5.2", false, effort_extended()),
                opt(
                    "google/gemini-2.5-pro",
                    "Gemini 2.5 Pro",
                    false,
                    effort_standard(),
                ),
            ],
            supports_streaming: true,
            supports_mcp: true,
            supports_hooks: true,
            supports_effort: true,
            supports_resume: true,
            supports_readonly: true,
            supports_tool_policy: true,
            required_env_keys: vec![
                "OPENAI_API_KEY".to_string(),
                "ANTHROPIC_API_KEY".to_string(),
                "GEMINI_API_KEY".to_string(),
                "GOOGLE_API_KEY".to_string(),
                "OLLAMA_HOST".to_string(),
            ],
            api_protocol: Some(
                crate::default_api_protocol_for_executor("zhuye")
                    .as_str()
                    .to_string(),
            ),
            base_url: None,
            has_api_key: false,
            api_key_preview: None,
            default_model: None,
            config_scope: None,
            models_fetched_at: None,
        },
        ExecutorDescriptor {
            id: "mock".to_string(),
            kind: "mock".to_string(),
            display_name: "离线 Mock Harness".to_string(),
            description: "确定性离线测试 Harness，无需外部大模型费用即可跑通全链路。".to_string(),
            builtin: true,
            configured: true,
            credential_source: "offline_mock".to_string(),
            default_effort: "medium".to_string(),
            effort_levels: vec!["medium".to_string()],
            models: vec![opt(
                "mock",
                "Mock Deterministic",
                true,
                vec!["medium".to_string()],
            )],
            supports_streaming: true,
            supports_mcp: false,
            supports_hooks: false,
            supports_effort: false,
            supports_resume: false,
            supports_readonly: true,
            supports_tool_policy: false,
            required_env_keys: vec![],
            api_protocol: None,
            base_url: None,
            has_api_key: false,
            api_key_preview: None,
            default_model: None,
            config_scope: None,
            models_fetched_at: None,
        },
        cli_desc(
            "claude-code",
            "Claude Code CLI",
            "Anthropic 官方编程 Agent CLI，支持深度代码库推理、Plan 只读模式、会话续跑与 MCP。",
            "high",
            vec![
                opt(
                    "claude-opus-4-6",
                    "Claude Opus 4.6",
                    false,
                    effort_standard(),
                ),
                opt(
                    "claude-sonnet-4-6",
                    "Claude Sonnet 4.6",
                    true,
                    effort_standard(),
                ),
                opt(
                    "claude-haiku-4-5",
                    "Claude Haiku 4.5",
                    false,
                    vec!["low".to_string()],
                ),
            ],
            CliCaps {
                supports_effort: true,
                supports_resume: true,
                supports_readonly: true,
                required_env_keys: &["ANTHROPIC_API_KEY"],
            },
        ),
        cli_desc(
            "codex",
            "Codex CLI",
            "OpenAI 终端代理，支持可调推理强度、沙盒隔离模式、会话续跑与 MCP。",
            "medium",
            vec![
                opt("gpt-5.3-codex", "GPT-5.3 Codex", true, effort_standard()),
                opt("gpt-5.2-codex", "GPT-5.2 Codex", false, effort_standard()),
                opt("o4-mini", "o4-mini", false, effort_standard()),
            ],
            CliCaps {
                supports_effort: true,
                supports_resume: true,
                supports_readonly: true,
                required_env_keys: &["OPENAI_API_KEY"],
            },
        ),
        cli_desc(
            "cursor",
            "Cursor Agent CLI",
            "Cursor 命令行 Agent 引擎，支持复合模型路由与 MCP。",
            "medium",
            vec![
                opt("auto", "Auto", true, effort_standard()),
                opt(
                    "claude-sonnet-4-6",
                    "Claude Sonnet 4.6",
                    false,
                    effort_standard(),
                ),
            ],
            CliCaps {
                supports_effort: false,
                supports_resume: false,
                supports_readonly: false,
                required_env_keys: &["CURSOR_API_KEY"],
            },
        ),
        cli_desc(
            "opencode",
            "OpenCode CLI",
            "开源多模型终端编码代理，可自由接入本地与云端端点及会话续跑。",
            "medium",
            vec![opt("default", "OpenCode Default", true, effort_standard())],
            CliCaps {
                supports_effort: false,
                supports_resume: true,
                supports_readonly: false,
                required_env_keys: &["OPENAI_API_KEY", "ANTHROPIC_API_KEY"],
            },
        ),
        cli_desc(
            "gemini-cli",
            "Gemini CLI",
            "Google 官方 Gemini 终端编程 Agent CLI，支持流式 JSON、沙盒只读与 MCP。",
            "high",
            vec![
                opt("gemini-2.5-pro", "Gemini 2.5 Pro", true, effort_standard()),
                opt(
                    "gemini-2.5-flash",
                    "Gemini 2.5 Flash",
                    false,
                    effort_standard(),
                ),
            ],
            CliCaps {
                supports_effort: false,
                supports_resume: true,
                supports_readonly: true,
                required_env_keys: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
            },
        ),
        cli_desc(
            "codebuddy",
            "CodeBuddy CLI",
            "腾讯云 CodeBuddy 工程智能助手 CLI，支持团队共享密钥兜底。",
            "medium",
            vec![
                opt("default", "CodeBuddy Default", true, effort_standard()),
                opt("deepseek-v3.2", "DeepSeek V3.2", false, effort_standard()),
            ],
            CliCaps {
                supports_effort: false,
                supports_resume: false,
                supports_readonly: true,
                required_env_keys: &["CODEBUDDY_API_KEY", "DEEPSEEK_API_KEY"],
            },
        ),
        cli_desc(
            "kimi-code",
            "Kimi Code CLI",
            "月之暗面 Kimi 长上下文代码 Agent CLI。",
            "medium",
            vec![
                opt("kimi-k2.5", "Kimi K2.5", true, effort_standard()),
                opt("kimi-for-coding", "Kimi Coding", false, effort_standard()),
            ],
            CliCaps {
                supports_effort: false,
                supports_resume: false,
                supports_readonly: false,
                required_env_keys: &["MOONSHOT_API_KEY", "KIMI_API_KEY"],
            },
        ),
        cli_desc(
            "deepseek",
            "DeepSeek CLI",
            "深度求索 DeepSeek 终端编码执行器。",
            "medium",
            vec![
                opt("deepseek-chat", "DeepSeek Chat", true, effort_standard()),
                opt(
                    "deepseek-reasoner",
                    "DeepSeek Reasoner",
                    false,
                    effort_standard(),
                ),
            ],
            CliCaps {
                supports_effort: true,
                supports_resume: false,
                supports_readonly: false,
                required_env_keys: &["DEEPSEEK_API_KEY"],
            },
        ),
        cli_desc(
            "pi",
            "Pi Coding Agent CLI",
            "轻量流式 JSONL 终端编码代理。",
            "medium",
            vec![opt("default", "Pi Default", true, effort_standard())],
            CliCaps {
                supports_effort: false,
                supports_resume: false,
                supports_readonly: false,
                required_env_keys: &["OPENAI_API_KEY", "ANTHROPIC_API_KEY"],
            },
        ),
        cli_desc(
            "antigravity",
            "Antigravity CLI",
            "Google DeepMind Antigravity 协同开发 CLI。",
            "high",
            vec![
                opt("gemini-2.5-pro", "Gemini 2.5 Pro", true, effort_standard()),
                opt(
                    "gemini-2.5-flash",
                    "Gemini 2.5 Flash",
                    false,
                    effort_standard(),
                ),
            ],
            CliCaps {
                supports_effort: true,
                supports_resume: false,
                supports_readonly: true,
                required_env_keys: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
            },
        ),
        cli_desc(
            "zcode",
            "ZCode CLI",
            "通用扩展编程终端代理适配器。",
            "medium",
            vec![opt("default", "ZCode Default", true, effort_standard())],
            CliCaps {
                supports_effort: false,
                supports_resume: false,
                supports_readonly: false,
                required_env_keys: &["ZCODE_API_KEY", "OPENAI_API_KEY"],
            },
        ),
        cli_desc(
            "acp",
            "ACP 通用协议 Agent",
            "遵循标准 JSONL / Agent Client Protocol 协议的通用外部 Agent 适配器。",
            "medium",
            vec![opt("default", "ACP Default", true, effort_standard())],
            CliCaps {
                supports_effort: true,
                supports_resume: true,
                supports_readonly: true,
                required_env_keys: &[],
            },
        ),
    ]
}

fn cli_desc(
    id: &str,
    display_name: &str,
    description: &str,
    default_effort: &str,
    models: Vec<ExecutorModelOption>,
    caps: CliCaps,
) -> ExecutorDescriptor {
    ExecutorDescriptor {
        id: id.to_string(),
        kind: "external_cli".to_string(),
        display_name: display_name.to_string(),
        description: description.to_string(),
        builtin: true,
        configured: false,
        credential_source: String::new(),
        default_effort: default_effort.to_string(),
        effort_levels: effort_standard(),
        models,
        supports_streaming: true,
        supports_mcp: true,
        supports_hooks: true,
        supports_effort: caps.supports_effort,
        supports_resume: caps.supports_resume,
        supports_readonly: caps.supports_readonly,
        supports_tool_policy: false,
        required_env_keys: caps
            .required_env_keys
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        api_protocol: Some(
            crate::default_api_protocol_for_executor(id)
                .as_str()
                .to_string(),
        ),
        base_url: None,
        has_api_key: false,
        api_key_preview: None,
        default_model: None,
        config_scope: None,
        models_fetched_at: None,
    }
}

/// 校验执行器标识是否为受支持的内建/外部适配器。
pub fn is_supported_executor(id: &str) -> bool {
    let norm = id.trim().to_ascii_lowercase();
    builtin_executor_catalog().iter().any(|d| d.id == norm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_matches_protocol_supported_harnesses_exactly() {
        let list = builtin_executor_catalog();
        assert_eq!(list.len(), flow_protocol::SUPPORTED_HARNESSES.len());
        for (id, display, _) in flow_protocol::SUPPORTED_HARNESSES {
            let desc = list
                .iter()
                .find(|d| d.id == *id)
                .unwrap_or_else(|| panic!("builtin_executor_catalog 缺少 {id}"));
            assert_eq!(desc.display_name, *display, "{id} 展示名未与 L0 对齐");
        }
        assert!(is_supported_executor("gemini-cli"));
        assert!(is_supported_executor("acp"));
    }
}
