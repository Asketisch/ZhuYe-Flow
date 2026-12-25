#![deny(warnings)]
//! 各外部 Agent CLI 提供方配置物化（技能/规则/MCP）与命令行参数组装。

use std::collections::BTreeMap;
use std::path::Path;

use flow_protocol::{McpServerSpec, McpTransport};
use serde_json::{Map, json};

use crate::HarnessError;
pub use crate::external::assets::materialize_cli_assets;
pub(crate) use crate::external::assets::{
    build_gate_mcp_args, build_standard_mcp_map, resolve_scoped_mcp_env, serialize_codex_mcp_toml,
};
use crate::external::parsers::StreamParserKind;

/// 超过该字节阈值的 Prompt 自动切换为 stdin 投递（避免触发 OS `ARG_MAX` / `E2BIG`）。
pub const STDIN_PROMPT_THRESHOLD_BYTES: usize = 32 * 1024;

/// 外部 CLI 组装完成后的调用参数与可选 stdin 载荷。
#[derive(Debug, Clone)]
pub struct PreparedInvocation {
    pub args: Vec<String>,
    pub stdin_payload: Option<String>,
}

/// 组装外部 CLI 调用参数所需的上下文。
pub struct ProviderInvokeContext<'a> {
    pub host_isolated_home: &'a Path,
    pub runtime_isolated_home: &'a str,
    pub gate_mcp_bin: &'a Path,
    pub gate_file_runtime: &'a str,
    pub vars_file_runtime: &'a str,
    pub manager_decision_file_runtime: Option<&'a str>,
    pub mcp_servers: &'a [McpServerSpec],
    pub extra_env: &'a BTreeMap<String, String>,
    pub prompt: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub resume_session_id: Option<&'a str>,
    pub extra_args: &'a [String],
    pub readonly: bool,
}

/// 支持的外部 Agent CLI 类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalProvider {
    ClaudeCode,
    Codex,
    Cursor,
    OpenCode,
    GeminiCli,
    CodeBuddy,
    KimiCode,
    DeepSeek,
    Pi,
    Antigravity,
    ZCode,
    Acp,
}

impl ExternalProvider {
    /// 按执行器唯一标识反查内建外部 CLI 提供方。
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "opencode" => Some(Self::OpenCode),
            "gemini-cli" => Some(Self::GeminiCli),
            "codebuddy" => Some(Self::CodeBuddy),
            "kimi-code" => Some(Self::KimiCode),
            "deepseek" => Some(Self::DeepSeek),
            "pi" => Some(Self::Pi),
            "antigravity" => Some(Self::Antigravity),
            "zcode" => Some(Self::ZCode),
            "acp" => Some(Self::Acp),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::GeminiCli => "gemini-cli",
            Self::CodeBuddy => "codebuddy",
            Self::KimiCode => "kimi-code",
            Self::DeepSeek => "deepseek",
            Self::Pi => "pi",
            Self::Antigravity => "antigravity",
            Self::ZCode => "zcode",
            Self::Acp => "acp",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code CLI",
            Self::Codex => "Codex CLI",
            Self::Cursor => "Cursor Agent CLI",
            Self::OpenCode => "OpenCode CLI",
            Self::GeminiCli => "Gemini CLI",
            Self::CodeBuddy => "CodeBuddy CLI",
            Self::KimiCode => "Kimi Code CLI",
            Self::DeepSeek => "DeepSeek CLI",
            Self::Pi => "Pi Coding Agent CLI",
            Self::Antigravity => "Antigravity CLI",
            Self::ZCode => "ZCode CLI",
            Self::Acp => "ACP 通用协议 Agent",
        }
    }

    pub fn stream_parser(self) -> StreamParserKind {
        match self {
            Self::ClaudeCode | Self::GeminiCli => StreamParserKind::ClaudeStreamJson,
            Self::Codex => StreamParserKind::CodexJsonl,
            _ => StreamParserKind::GenericJsonl,
        }
    }

    pub fn supports_effort(self) -> bool {
        matches!(
            self,
            Self::ClaudeCode | Self::Codex | Self::DeepSeek | Self::Antigravity | Self::Acp
        )
    }

    pub fn supports_resume(self) -> bool {
        matches!(
            self,
            Self::ClaudeCode | Self::Codex | Self::OpenCode | Self::GeminiCli | Self::Acp
        )
    }

    pub fn supports_readonly(self) -> bool {
        matches!(
            self,
            Self::ClaudeCode
                | Self::Codex
                | Self::GeminiCli
                | Self::CodeBuddy
                | Self::Antigravity
                | Self::Acp
        )
    }

    pub fn required_env_keys(self) -> Vec<String> {
        let keys: &[&str] = match self {
            Self::ClaudeCode => &["ANTHROPIC_API_KEY"],
            Self::Codex => &["OPENAI_API_KEY"],
            Self::Cursor => &["CURSOR_API_KEY"],
            Self::OpenCode | Self::Pi => &["OPENAI_API_KEY", "ANTHROPIC_API_KEY"],
            Self::GeminiCli | Self::Antigravity => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
            Self::CodeBuddy => &["CODEBUDDY_API_KEY", "DEEPSEEK_API_KEY"],
            Self::KimiCode => &["MOONSHOT_API_KEY", "KIMI_API_KEY"],
            Self::DeepSeek => &["DEEPSEEK_API_KEY"],
            Self::ZCode => &["ZCODE_API_KEY", "OPENAI_API_KEY"],
            Self::Acp => &[],
        };
        keys.iter().map(|s| (*s).to_string()).collect()
    }

    pub fn default_binary(self) -> String {
        let env_key = match self {
            Self::ClaudeCode => "ZHUYE_FLOW_CLI_BIN_CLAUDE_CODE",
            Self::Codex => "ZHUYE_FLOW_CLI_BIN_CODEX",
            Self::Cursor => "ZHUYE_FLOW_CLI_BIN_CURSOR",
            Self::OpenCode => "ZHUYE_FLOW_CLI_BIN_OPENCODE",
            _ => return crate::external::provider_extra::extra_binary(self),
        };
        if let Ok(val) = std::env::var(env_key)
            && !val.trim().is_empty()
        {
            return val;
        }
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor-agent",
            Self::OpenCode => "opencode",
            _ => unreachable!(),
        }
        .to_string()
    }
}

/// 为目标外部 CLI 在私有 `isolated_home` 下物化 MCP 配置并组装命令行参数与可选 stdin。
pub fn prepare_provider_invocation(
    provider: ExternalProvider,
    ctx: &ProviderInvokeContext<'_>,
) -> Result<PreparedInvocation, HarnessError> {
    let mcp_args = build_gate_mcp_args(
        ctx.gate_file_runtime,
        ctx.vars_file_runtime,
        ctx.manager_decision_file_runtime,
    );
    let gate_cmd = ctx.gate_mcp_bin.to_string_lossy().into_owned();
    let standard_mcp_map =
        build_standard_mcp_map(&gate_cmd, &mcp_args, ctx.mcp_servers, ctx.extra_env);
    let large_prompt = ctx.prompt.len() > STDIN_PROMPT_THRESHOLD_BYTES;

    let mut prepared = match provider {
        ExternalProvider::ClaudeCode => {
            let mcp_cfg_host = ctx.host_isolated_home.join("claude_mcp.json");
            let mcp_cfg_runtime = format!(
                "{}/claude_mcp.json",
                ctx.runtime_isolated_home.trim_end_matches('/')
            );
            let doc = json!({ "mcpServers": standard_mcp_map });
            std::fs::write(
                &mcp_cfg_host,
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
                "--verbose".to_string(),
                "--mcp-config".to_string(),
                mcp_cfg_runtime,
                "--permission-mode".to_string(),
                if ctx.readonly {
                    "plan"
                } else {
                    "bypassPermissions"
                }
                .to_string(),
            ];
            if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(ef) = ctx.effort.filter(|s| !s.trim().is_empty()) {
                args.push("--effort".to_string());
                args.push(ef.to_string());
            }
            if let Some(sid) = ctx.resume_session_id.filter(|s| !s.trim().is_empty()) {
                args.push("--resume".to_string());
                args.push(sid.to_string());
            }
            PreparedInvocation {
                args,
                stdin_payload,
            }
        }
        ExternalProvider::Codex => {
            let codex_dir = ctx.host_isolated_home.join(".codex");
            std::fs::create_dir_all(&codex_dir)?;
            let cfg_toml =
                serialize_codex_mcp_toml(&gate_cmd, &mcp_args, ctx.mcp_servers, ctx.extra_env)?;
            std::fs::write(codex_dir.join("config.toml"), cfg_toml)?;
            let mut args = vec!["exec".to_string()];
            if let Some(sid) = ctx.resume_session_id.filter(|s| !s.trim().is_empty()) {
                args.push("resume".to_string());
                args.push(sid.to_string());
            }
            args.extend([
                "--json".to_string(),
                "--sandbox".to_string(),
                if ctx.readonly {
                    "read-only"
                } else {
                    "workspace-write"
                }
                .to_string(),
            ]);
            if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(ef) = ctx.effort.filter(|s| !s.trim().is_empty()) {
                args.push("-c".to_string());
                args.push(format!("model_reasoning_effort={ef:?}"));
            }
            let stdin_payload = if large_prompt {
                args.push("-".to_string());
                Some(ctx.prompt.to_string())
            } else {
                args.push(ctx.prompt.to_string());
                None
            };
            PreparedInvocation {
                args,
                stdin_payload,
            }
        }
        ExternalProvider::Cursor => {
            let cursor_dir = ctx.host_isolated_home.join(".cursor");
            std::fs::create_dir_all(&cursor_dir)?;
            let doc = json!({ "mcpServers": standard_mcp_map });
            std::fs::write(
                cursor_dir.join("mcp.json"),
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "--print".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ];
            if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(ctx.prompt.to_string());
            PreparedInvocation {
                args,
                stdin_payload: None,
            }
        }
        ExternalProvider::OpenCode => {
            let oc_dir = ctx.host_isolated_home.join(".config").join("opencode");
            std::fs::create_dir_all(&oc_dir)?;
            let mut oc_mcp = Map::new();
            let mut gate_arr = vec![gate_cmd];
            gate_arr.extend(mcp_args);
            oc_mcp.insert(
                "zhuye_flow_gate".to_string(),
                json!({ "type": "local", "command": gate_arr }),
            );
            for srv in ctx.mcp_servers {
                match &srv.transport {
                    McpTransport::Stdio { command, args, env } => {
                        let mut cmd_arr = vec![command.clone()];
                        cmd_arr.extend(args.clone());
                        let scoped = resolve_scoped_mcp_env(env, ctx.extra_env);
                        oc_mcp.insert(
                            srv.key.clone(),
                            json!({ "type": "local", "command": cmd_arr, "environment": scoped }),
                        );
                    }
                    McpTransport::StreamableHttp { url, headers } => {
                        oc_mcp.insert(
                            srv.key.clone(),
                            json!({ "type": "remote", "url": url, "headers": headers }),
                        );
                    }
                }
            }
            let doc = json!({ "mcp": oc_mcp });
            std::fs::write(
                oc_dir.join("opencode.json"),
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
            ];
            if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty()) {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(sid) = ctx.resume_session_id.filter(|s| !s.trim().is_empty()) {
                args.push("--session".to_string());
                args.push(sid.to_string());
            }
            args.push(ctx.prompt.to_string());
            PreparedInvocation {
                args,
                stdin_payload: None,
            }
        }
        other => crate::external::provider_extra::prepare_extra_invocation(
            other,
            ctx,
            &standard_mcp_map,
            large_prompt,
        )?,
    };

    if !ctx.extra_args.is_empty() {
        prepared.args.extend(ctx.extra_args.iter().cloned());
    }
    Ok(prepared)
}
