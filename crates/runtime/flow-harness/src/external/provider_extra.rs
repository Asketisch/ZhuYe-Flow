//! 扩展外部 CLI 适配器清单（Gemini CLI / CodeBuddy / Kimi Code / DeepSeek / Pi / Antigravity / ZCode / ACP）与参数组装。

use serde_json::{Map, Value, json};

use crate::HarnessError;
use crate::external::providers::{ExternalProvider, PreparedInvocation, ProviderInvokeContext};

/// 解析扩展 CLI 提供方的环境变量覆盖与默认可执行程序名。
pub(crate) fn extra_binary(provider: ExternalProvider) -> String {
    let env_key = match provider {
        ExternalProvider::GeminiCli => "ZHUYE_FLOW_CLI_BIN_GEMINI",
        ExternalProvider::CodeBuddy => "ZHUYE_FLOW_CLI_BIN_CODEBUDDY",
        ExternalProvider::KimiCode => "ZHUYE_FLOW_CLI_BIN_KIMI_CODE",
        ExternalProvider::DeepSeek => "ZHUYE_FLOW_CLI_BIN_DEEPSEEK",
        ExternalProvider::Pi => "ZHUYE_FLOW_CLI_BIN_PI",
        ExternalProvider::Antigravity => "ZHUYE_FLOW_CLI_BIN_ANTIGRAVITY",
        ExternalProvider::ZCode => "ZHUYE_FLOW_CLI_BIN_ZCODE",
        ExternalProvider::Acp => "ZHUYE_FLOW_CLI_BIN_ACP",
        _ => "",
    };
    if !env_key.is_empty()
        && let Ok(val) = std::env::var(env_key)
        && !val.trim().is_empty()
    {
        return val;
    }
    match provider {
        ExternalProvider::GeminiCli => "gemini",
        ExternalProvider::CodeBuddy => "codebuddy",
        ExternalProvider::KimiCode => "kimi",
        ExternalProvider::DeepSeek => "deepseek",
        ExternalProvider::Pi => "pi",
        ExternalProvider::Antigravity => "agy",
        ExternalProvider::ZCode => "zcode",
        ExternalProvider::Acp => "acp-agent",
        _ => "agent",
    }
    .to_string()
}

/// 为扩展 CLI 物化标准 MCP 配置并组装命令行调用参数及可选 stdin 载荷。
pub(crate) fn prepare_extra_invocation(
    provider: ExternalProvider,
    ctx: &ProviderInvokeContext<'_>,
    standard_mcp_map: &Map<String, Value>,
    large_prompt: bool,
) -> Result<PreparedInvocation, HarnessError> {
    let mcp_host = ctx.host_isolated_home.join("mcp.json");
    let mcp_runtime = format!(
        "{}/mcp.json",
        ctx.runtime_isolated_home.trim_end_matches('/')
    );
    let doc = json!({ "mcpServers": standard_mcp_map });
    std::fs::write(
        &mcp_host,
        serde_json::to_vec_pretty(&doc).unwrap_or_default(),
    )?;

    if provider == ExternalProvider::GeminiCli {
        // Gemini CLI 读取 `$HOME/.gemini/settings.json` 中的 mcpServers 配置
        let gemini_dir = ctx.host_isolated_home.join(".gemini");
        std::fs::create_dir_all(&gemini_dir)?;
        std::fs::write(
            gemini_dir.join("settings.json"),
            serde_json::to_vec_pretty(&doc).unwrap_or_default(),
        )?;
        let (prompt_arg, stdin_payload) = if large_prompt {
            ("-".to_string(), Some(ctx.prompt.to_string()))
        } else {
            (ctx.prompt.to_string(), None)
        };
        let mut args = vec![
            "-p".to_string(),
            prompt_arg,
            "--output-format".to_string(),
            "stream-json".to_string(),
        ];
        if ctx.readonly {
            args.push("--sandbox".to_string());
        } else {
            args.push("--yolo".to_string());
        }
        if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
            args.push("--model".to_string());
            args.push(m.to_string());
        }
        if let Some(sid) = ctx.resume_session_id.filter(|s| !s.trim().is_empty()) {
            args.push("--resume".to_string());
            args.push(sid.to_string());
        }
        return Ok(PreparedInvocation {
            args,
            stdin_payload,
        });
    }

    if provider == ExternalProvider::Acp {
        // ACP 通用协议模式：通过 stdin 下发 JSONL 提示词信封，消费 stdout JSONL 事件流
        let mut args = vec![
            "--stdio-jsonl".to_string(),
            "--mcp-config".to_string(),
            mcp_runtime,
        ];
        if ctx.readonly {
            args.push("--read-only".to_string());
        }
        if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
            args.push("--model".to_string());
            args.push(m.to_string());
        }
        if let Some(ef) = ctx.effort.filter(|s| !s.trim().is_empty()) {
            args.push("--effort".to_string());
            args.push(ef.to_string());
        }
        let envelope = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/prompt",
            "params": {
                "prompt": ctx.prompt,
                "model": ctx.model,
                "effort": ctx.effort,
                "readonly": ctx.readonly,
                "resume_session_id": ctx.resume_session_id,
            }
        });
        return Ok(PreparedInvocation {
            args,
            stdin_payload: Some(format!("{envelope}\n")),
        });
    }

    let mut args = match provider {
        ExternalProvider::CodeBuddy => vec![
            "-p".to_string(),
            ctx.prompt.to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--mcp-config".to_string(),
            mcp_runtime,
        ],
        ExternalProvider::KimiCode => vec![
            "--print".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--mcp-config-file".to_string(),
            mcp_runtime,
            "-c".to_string(),
            ctx.prompt.to_string(),
        ],
        ExternalProvider::Pi => vec![
            "--mode".to_string(),
            "json".to_string(),
            "-p".to_string(),
            ctx.prompt.to_string(),
        ],
        ExternalProvider::Antigravity | ExternalProvider::DeepSeek | ExternalProvider::ZCode => {
            vec![
                "run".to_string(),
                "--json".to_string(),
                "--mcp-config".to_string(),
                mcp_runtime,
                ctx.prompt.to_string(),
            ]
        }
        _ => vec![ctx.prompt.to_string()],
    };

    if ctx.readonly
        && matches!(
            provider,
            ExternalProvider::CodeBuddy | ExternalProvider::Antigravity
        )
    {
        args.push("--read-only".to_string());
    }
    if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    if let Some(ef) = ctx.effort.filter(|s| !s.trim().is_empty())
        && matches!(
            provider,
            ExternalProvider::DeepSeek | ExternalProvider::Antigravity
        )
    {
        args.push("--effort".to_string());
        args.push(ef.to_string());
    }
    Ok(PreparedInvocation {
        args,
        stdin_payload: None,
    })
}
