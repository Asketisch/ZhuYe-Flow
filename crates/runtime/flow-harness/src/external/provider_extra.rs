//! 扩展外部 CLI 适配器清单（CodeBuddy / Kimi Code / DeepSeek / Pi / Antigravity / ZCode）与参数组装。

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::HarnessError;
use crate::external::providers::ExternalProvider;

/// 解析扩展 CLI 提供方的环境变量覆盖与默认可执行程序名。
pub(crate) fn extra_binary(provider: ExternalProvider) -> String {
    let env_key = match provider {
        ExternalProvider::CodeBuddy => "ZHUYE_FLOW_CLI_BIN_CODEBUDDY",
        ExternalProvider::KimiCode => "ZHUYE_FLOW_CLI_BIN_KIMI_CODE",
        ExternalProvider::DeepSeek => "ZHUYE_FLOW_CLI_BIN_DEEPSEEK",
        ExternalProvider::Pi => "ZHUYE_FLOW_CLI_BIN_PI",
        ExternalProvider::Antigravity => "ZHUYE_FLOW_CLI_BIN_ANTIGRAVITY",
        ExternalProvider::ZCode => "ZHUYE_FLOW_CLI_BIN_ZCODE",
        _ => "",
    };
    if !env_key.is_empty()
        && let Ok(val) = std::env::var(env_key)
        && !val.trim().is_empty()
    {
        return val;
    }
    match provider {
        ExternalProvider::CodeBuddy => "codebuddy",
        ExternalProvider::KimiCode => "kimi",
        ExternalProvider::DeepSeek => "deepseek",
        ExternalProvider::Pi => "pi",
        ExternalProvider::Antigravity => "agy",
        ExternalProvider::ZCode => "zcode",
        _ => "agent",
    }
    .to_string()
}

/// 为扩展 CLI 物化标准 MCP 配置并组装命令行调用参数。
pub(crate) fn prepare_extra_args(
    provider: ExternalProvider,
    host_isolated_home: &Path,
    runtime_isolated_home: &str,
    standard_mcp_map: &Map<String, Value>,
    prompt: &str,
    model: Option<&str>,
    readonly: bool,
) -> Result<Vec<String>, HarnessError> {
    let mcp_host = host_isolated_home.join("mcp.json");
    let mcp_runtime = format!("{}/mcp.json", runtime_isolated_home.trim_end_matches('/'));
    let doc = json!({ "mcpServers": standard_mcp_map });
    std::fs::write(
        &mcp_host,
        serde_json::to_vec_pretty(&doc).unwrap_or_default(),
    )?;

    let mut args = match provider {
        ExternalProvider::CodeBuddy => vec![
            "-p".to_string(),
            prompt.to_string(),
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
            prompt.to_string(),
        ],
        ExternalProvider::Pi => vec![
            "--mode".to_string(),
            "json".to_string(),
            "-p".to_string(),
            prompt.to_string(),
        ],
        ExternalProvider::Antigravity | ExternalProvider::DeepSeek | ExternalProvider::ZCode => {
            vec![
                "run".to_string(),
                "--json".to_string(),
                "--mcp-config".to_string(),
                mcp_runtime,
                prompt.to_string(),
            ]
        }
        _ => vec![prompt.to_string()],
    };

    if readonly
        && matches!(
            provider,
            ExternalProvider::CodeBuddy | ExternalProvider::Antigravity
        )
    {
        args.push("--read-only".to_string());
    }
    if let Some(m) = model {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    Ok(args)
}
