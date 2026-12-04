#![deny(warnings)]
//! 各外部 Agent CLI 提供方（Claude Code / Codex / Cursor / OpenCode）配置物化与事件归一化。

use std::path::Path;

use chrono::Utc;
use flow_protocol::{FlowEvent, FlowEventCategory, TokenUsage};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::HarnessError;

/// 支持的外部 Agent CLI 类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalProvider {
    ClaudeCode,
    Codex,
    Cursor,
    OpenCode,
}

impl ExternalProvider {
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code CLI",
            Self::Codex => "Codex CLI",
            Self::Cursor => "Cursor Agent CLI",
            Self::OpenCode => "OpenCode CLI",
        }
    }

    pub fn default_binary(self) -> String {
        let env_key = match self {
            Self::ClaudeCode => "ZHUYE_FLOW_CLI_BIN_CLAUDE_CODE",
            Self::Codex => "ZHUYE_FLOW_CLI_BIN_CODEX",
            Self::Cursor => "ZHUYE_FLOW_CLI_BIN_CURSOR",
            Self::OpenCode => "ZHUYE_FLOW_CLI_BIN_OPENCODE",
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
        }
        .to_string()
    }
}

/// 为目标外部 CLI 在私有 `isolated_home` 下物化 MCP 配置文件并组装命令行参数。
#[allow(clippy::too_many_arguments)]
pub fn prepare_provider_invocation(
    provider: ExternalProvider,
    isolated_home: &Path,
    gate_mcp_bin: &Path,
    gate_file: &Path,
    vars_file: &Path,
    prompt: &str,
    model: Option<&str>,
    readonly: bool,
) -> Result<Vec<String>, HarnessError> {
    let mcp_args = vec![
        "--output-file".to_string(),
        gate_file.to_string_lossy().into_owned(),
        "--vars-file".to_string(),
        vars_file.to_string_lossy().into_owned(),
    ];
    let gate_cmd = gate_mcp_bin.to_string_lossy().into_owned();

    match provider {
        ExternalProvider::ClaudeCode => {
            let mcp_cfg = isolated_home.join("claude_mcp.json");
            let doc = json!({
                "mcpServers": {
                    "zhuye_flow_gate": {
                        "command": gate_cmd,
                        "args": mcp_args
                    }
                }
            });
            std::fs::write(
                &mcp_cfg,
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "-p".to_string(),
                prompt.to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
                "--mcp-config".to_string(),
                mcp_cfg.to_string_lossy().into_owned(),
                "--permission-mode".to_string(),
                if readonly {
                    "plan"
                } else {
                    "bypassPermissions"
                }
                .to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            Ok(args)
        }
        ExternalProvider::Codex => {
            let codex_dir = isolated_home.join(".codex");
            std::fs::create_dir_all(&codex_dir)?;
            let cfg_toml = format!(
                "[mcp_servers.zhuye_flow_gate]\ncommand = {gate_cmd:?}\nargs = {mcp_args:?}\n"
            );
            std::fs::write(codex_dir.join("config.toml"), cfg_toml)?;
            let mut args = vec![
                "exec".to_string(),
                "--json".to_string(),
                "--sandbox".to_string(),
                if readonly {
                    "read-only"
                } else {
                    "workspace-write"
                }
                .to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
            Ok(args)
        }
        ExternalProvider::Cursor => {
            let cursor_dir = isolated_home.join(".cursor");
            std::fs::create_dir_all(&cursor_dir)?;
            let doc = json!({
                "mcpServers": {
                    "zhuye_flow_gate": {
                        "command": gate_cmd,
                        "args": mcp_args
                    }
                }
            });
            std::fs::write(
                cursor_dir.join("mcp.json"),
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "--print".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
            Ok(args)
        }
        ExternalProvider::OpenCode => {
            let oc_dir = isolated_home.join(".config").join("opencode");
            std::fs::create_dir_all(&oc_dir)?;
            let mut cmd_arr = vec![gate_cmd];
            cmd_arr.extend(mcp_args);
            let doc = json!({
                "mcp": {
                    "zhuye_flow_gate": {
                        "type": "local",
                        "command": cmd_arr
                    }
                }
            });
            std::fs::write(
                oc_dir.join("opencode.json"),
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
            Ok(args)
        }
    }
}

/// 将外部 CLI 的单行 `stream-json` 或纯文本日志归一化为 [`FlowEvent`] 与文本/用量增量。
pub fn normalize_external_line(
    provider: ExternalProvider,
    run_id: Uuid,
    node_id: &str,
    line: &str,
) -> (FlowEvent, Option<String>, Option<TokenUsage>) {
    if let Ok(val) = serde_json::from_str::<Value>(line) {
        let typ = val
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("message");
        let category = match typ {
            "tool_use" | "tool_call" | "tool_result" => FlowEventCategory::Tool,
            "usage" => FlowEventCategory::Usage,
            "assistant" | "text" | "result" | "message" => FlowEventCategory::Model,
            _ => FlowEventCategory::Log,
        };
        let text = val
            .get("result")
            .or_else(|| val.get("text"))
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let usage = val.get("usage").map(|u| TokenUsage {
            input_tokens: u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
            output_tokens: u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
            cache_read_tokens: u
                .get("cache_read_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            cost_usd: val
                .get("total_cost_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
        });
        let ev = FlowEvent {
            seq: 0,
            run_id,
            node_id: Some(node_id.to_string()),
            category,
            event_type: format!("external.{}.{typ}", provider.id()),
            payload: val,
            timestamp: Utc::now(),
        };
        return (ev, text, usage);
    }

    (
        FlowEvent {
            seq: 0,
            run_id,
            node_id: Some(node_id.to_string()),
            category: FlowEventCategory::Log,
            event_type: format!("external.{}.stdout", provider.id()),
            payload: json!({ "line": line }),
            timestamp: Utc::now(),
        },
        Some(line.to_string()),
        None,
    )
}
