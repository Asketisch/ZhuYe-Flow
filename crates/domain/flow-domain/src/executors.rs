//! 执行器（Harness）目录与全球主流编码模型清单。

use flow_protocol::{ExecutorDescriptor, ExecutorModelOption};

fn effort_standard() -> Vec<String> {
    vec!["low".to_string(), "medium".to_string(), "high".to_string()]
}

fn opt(id: &str, label: &str, is_default: bool, efforts: Vec<String>) -> ExecutorModelOption {
    ExecutorModelOption {
        id: id.to_string(),
        label: label.to_string(),
        reasoning_efforts: efforts,
        is_default,
    }
}

/// 返回平台全部受支持执行器目录（含原生 `zhuye`、`mock` 与 10 种主流外部 CLI）。
pub fn builtin_executor_catalog() -> Vec<ExecutorDescriptor> {
    vec![
        ExecutorDescriptor {
            id: "zhuye".to_string(),
            kind: "native".to_string(),
            display_name: "ZhuYe Native Engine".to_string(),
            description: "进程内原生多代理引擎，零外部 CLI 开销，直连 MCP 与门禁。".to_string(),
            builtin: true,
            configured: true,
            credential_source: "platform_native".to_string(),
            default_effort: "medium".to_string(),
            effort_levels: effort_standard(),
            models: vec![
                opt("default", "默认推理模型", true, effort_standard()),
                opt(
                    "deepseek-reasoner",
                    "DeepSeek Reasoner",
                    false,
                    effort_standard(),
                ),
                opt(
                    "claude-sonnet-4-6",
                    "Claude Sonnet 4.6",
                    false,
                    effort_standard(),
                ),
                opt("gpt-5.2", "GPT-5.2", false, effort_standard()),
            ],
        },
        ExecutorDescriptor {
            id: "mock".to_string(),
            kind: "mock".to_string(),
            display_name: "Offline Mock Harness".to_string(),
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
        },
        cli_desc(
            "claude-code",
            "Claude Code CLI",
            "Anthropic 官方编程 Agent CLI，支持深度代码库推理与 MCP。",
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
        ),
        cli_desc(
            "codex",
            "OpenAI Codex CLI",
            "OpenAI 终端代理，支持可调推理强度与沙盒指令执行。",
            "medium",
            vec![
                opt("gpt-5.3-codex", "GPT-5.3 Codex", true, effort_standard()),
                opt("gpt-5.2-codex", "GPT-5.2 Codex", false, effort_standard()),
                opt("o4-mini", "o4-mini", false, effort_standard()),
            ],
        ),
        cli_desc(
            "cursor",
            "Cursor Agent CLI",
            "Cursor 命令行 Agent 引擎，支持复合模型路由。",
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
        ),
        cli_desc(
            "opencode",
            "OpenCode CLI",
            "开源多模型终端编码代理，可自由接入本地与云端端点。",
            "medium",
            vec![opt("default", "OpenCode Default", true, effort_standard())],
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
        ),
        cli_desc(
            "pi",
            "Pi Coding Agent CLI",
            "轻量流式 JSONL 终端编码代理。",
            "medium",
            vec![opt("default", "Pi Default", true, effort_standard())],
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
        ),
        cli_desc(
            "zcode",
            "ZCode CLI",
            "通用扩展编程终端代理适配器。",
            "medium",
            vec![opt("default", "ZCode Default", true, effort_standard())],
        ),
    ]
}

fn cli_desc(
    id: &str,
    display_name: &str,
    description: &str,
    default_effort: &str,
    models: Vec<ExecutorModelOption>,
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
    fn catalog_contains_all_twelve_executors() {
        let list = builtin_executor_catalog();
        assert_eq!(list.len(), 12);
        assert!(is_supported_executor("zhuye"));
        assert!(is_supported_executor("codebuddy"));
        assert!(is_supported_executor("kimi-code"));
        assert!(is_supported_executor("antigravity"));
        assert!(is_supported_executor("zcode"));
    }
}
