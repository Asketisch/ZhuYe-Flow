#![deny(warnings)]
//! 各外部 Agent CLI 提供方（Claude Code / Codex / Cursor / OpenCode）配置物化与事件归一化。

use std::collections::BTreeMap;
use std::path::Path;

use flow_protocol::{
    FlowEvent, FlowEventCategory, McpServerSpec, McpTransport, RuleSpec, SkillSpec, TokenUsage,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::HarnessError;

/// 将外部 CLI 所需的技能清单物化至私有 HOME，并返回附带角色规范前缀的完整提示词。
pub fn materialize_cli_assets(
    isolated_home: &Path,
    skills: &[SkillSpec],
    rules: &[RuleSpec],
    role_prompt: Option<&str>,
    raw_prompt: &str,
) -> Result<String, HarnessError> {
    if !skills.is_empty() {
        for base in [".claude/skills", ".codex/skills", ".agents/skills"] {
            let root = isolated_home.join(base);
            for skill in skills {
                let safe_key: String = skill
                    .key
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let dir = root.join(safe_key);
                std::fs::create_dir_all(&dir)?;
                std::fs::write(
                    dir.join("SKILL.md"),
                    format!("# {}\n\n{}\n", skill.name, skill.content),
                )?;
                for (rel, body) in &skill.files {
                    if let Ok(clean) = flow_domain::validate_workspace_rel_path(rel, false) {
                        let target = dir.join(clean);
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        std::fs::write(target, body.as_bytes())?;
                    }
                }
            }
        }
    }

    let mut sections = Vec::new();
    if let Some(rp) = role_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!("# 角色设定\n{rp}"));
    }
    if !rules.is_empty() {
        let mut sorted = rules.to_vec();
        sorted.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.key.cmp(&b.key)));
        let lines: Vec<String> = sorted
            .iter()
            .map(|r| {
                if r.content.trim().is_empty() {
                    format!("- {}: {}", r.name, r.description)
                } else {
                    format!("## {} ({})\n{}", r.name, r.key, r.content.trim())
                }
            })
            .collect();
        let rules_doc = format!("# 强制工程规范\n{}", lines.join("\n\n"));
        std::fs::write(isolated_home.join("AGENTS.md"), &rules_doc)?;
        std::fs::write(isolated_home.join("CLAUDE.md"), &rules_doc)?;
        sections.push(rules_doc);
    }
    if sections.is_empty() {
        Ok(raw_prompt.to_string())
    } else {
        Ok(format!(
            "{}\n\n# 节点任务\n{}",
            sections.join("\n\n"),
            raw_prompt
        ))
    }
}

fn format_toml_array(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| format!("{s:?}")).collect();
    format!("[{}]", quoted.join(", "))
}

/// 支持的外部 Agent CLI 类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalProvider {
    ClaudeCode,
    Codex,
    Cursor,
    OpenCode,
    CodeBuddy,
    KimiCode,
    DeepSeek,
    Pi,
    Antigravity,
    ZCode,
}

impl ExternalProvider {
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::CodeBuddy => "codebuddy",
            Self::KimiCode => "kimi-code",
            Self::DeepSeek => "deepseek",
            Self::Pi => "pi",
            Self::Antigravity => "antigravity",
            Self::ZCode => "zcode",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code CLI",
            Self::Codex => "Codex CLI",
            Self::Cursor => "Cursor Agent CLI",
            Self::OpenCode => "OpenCode CLI",
            Self::CodeBuddy => "CodeBuddy CLI",
            Self::KimiCode => "Kimi Code CLI",
            Self::DeepSeek => "DeepSeek CLI",
            Self::Pi => "Pi Coding Agent CLI",
            Self::Antigravity => "Antigravity CLI",
            Self::ZCode => "ZCode CLI",
        }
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

/// 为目标外部 CLI 在私有 `isolated_home` 下物化 MCP 配置文件（含门禁桥接与角色 MCP）并组装命令行参数。
#[allow(clippy::too_many_arguments)]
pub fn prepare_provider_invocation(
    provider: ExternalProvider,
    host_isolated_home: &Path,
    runtime_isolated_home: &str,
    gate_mcp_bin: &Path,
    gate_file_runtime: &str,
    vars_file_runtime: &str,
    mcp_servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
    prompt: &str,
    model: Option<&str>,
    readonly: bool,
) -> Result<Vec<String>, HarnessError> {
    let mcp_args = vec![
        "--output-file".to_string(),
        gate_file_runtime.to_string(),
        "--vars-file".to_string(),
        vars_file_runtime.to_string(),
    ];
    let gate_cmd = gate_mcp_bin.to_string_lossy().into_owned();

    let mut standard_mcp_map = serde_json::Map::new();
    standard_mcp_map.insert(
        "zhuye_flow_gate".to_string(),
        json!({ "command": gate_cmd, "args": mcp_args }),
    );
    for srv in mcp_servers {
        match &srv.transport {
            McpTransport::Stdio { command, args, env } => {
                let mut merged = serde_json::Map::new();
                for (k, v) in extra_env {
                    merged.insert(k.clone(), json!(v));
                }
                for (k, v) in env {
                    merged.insert(k.clone(), json!(v));
                }
                standard_mcp_map.insert(
                    srv.key.clone(),
                    json!({
                        "command": command,
                        "args": args,
                        "env": merged,
                    }),
                );
            }
            McpTransport::StreamableHttp { url, headers } => {
                standard_mcp_map.insert(
                    srv.key.clone(),
                    json!({
                        "type": "http",
                        "url": url,
                        "headers": headers,
                    }),
                );
            }
        }
    }

    match provider {
        ExternalProvider::ClaudeCode => {
            let mcp_cfg_host = host_isolated_home.join("claude_mcp.json");
            let mcp_cfg_runtime = format!(
                "{}/claude_mcp.json",
                runtime_isolated_home.trim_end_matches('/')
            );
            let doc = json!({ "mcpServers": standard_mcp_map });
            std::fs::write(
                &mcp_cfg_host,
                serde_json::to_vec_pretty(&doc).unwrap_or_default(),
            )?;
            let mut args = vec![
                "-p".to_string(),
                prompt.to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
                "--mcp-config".to_string(),
                mcp_cfg_runtime,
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
            let codex_dir = host_isolated_home.join(".codex");
            std::fs::create_dir_all(&codex_dir)?;
            let mut cfg_toml = format!(
                "[mcp_servers.zhuye_flow_gate]\ncommand = {gate_cmd:?}\nargs = {}\n",
                format_toml_array(&mcp_args)
            );
            for srv in mcp_servers {
                match &srv.transport {
                    McpTransport::Stdio { command, args, env } => {
                        cfg_toml.push_str(&format!(
                            "\n[mcp_servers.{}]\ncommand = {command:?}\nargs = {}\n",
                            srv.key,
                            format_toml_array(args)
                        ));
                        if !env.is_empty() {
                            cfg_toml.push_str(&format!("[mcp_servers.{}.env]\n", srv.key));
                            for (k, v) in env {
                                cfg_toml.push_str(&format!("{k} = {v:?}\n"));
                            }
                        }
                    }
                    McpTransport::StreamableHttp { url, headers } => {
                        cfg_toml.push_str(&format!("\n[mcp_servers.{}]\nurl = {url:?}\n", srv.key));
                        if !headers.is_empty() {
                            cfg_toml.push_str(&format!("[mcp_servers.{}.http_headers]\n", srv.key));
                            for (k, v) in headers {
                                cfg_toml.push_str(&format!("{k} = {v:?}\n"));
                            }
                        }
                    }
                }
            }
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
            let cursor_dir = host_isolated_home.join(".cursor");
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
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
            Ok(args)
        }
        ExternalProvider::OpenCode => {
            let oc_dir = host_isolated_home.join(".config").join("opencode");
            std::fs::create_dir_all(&oc_dir)?;
            let mut oc_mcp = serde_json::Map::new();
            let mut gate_arr = vec![gate_cmd];
            gate_arr.extend(mcp_args);
            oc_mcp.insert(
                "zhuye_flow_gate".to_string(),
                json!({ "type": "local", "command": gate_arr }),
            );
            for srv in mcp_servers {
                match &srv.transport {
                    McpTransport::Stdio { command, args, env } => {
                        let mut cmd_arr = vec![command.clone()];
                        cmd_arr.extend(args.clone());
                        oc_mcp.insert(
                            srv.key.clone(),
                            json!({ "type": "local", "command": cmd_arr, "environment": env }),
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
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
            Ok(args)
        }
        other => crate::external::provider_extra::prepare_extra_args(
            other,
            host_isolated_home,
            runtime_isolated_home,
            &standard_mcp_map,
            prompt,
            model,
            readonly,
        ),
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
        let (category, stream) = match typ {
            "tool_use" | "tool_call" | "tool_result" | "item.started" | "item.completed" => {
                (FlowEventCategory::Tool, None)
            }
            "usage" => (FlowEventCategory::Usage, None),
            "thinking" | "reasoning" => (FlowEventCategory::Model, Some("thinking".to_string())),
            "assistant" | "text" | "result" | "message" | "content_block_delta" => {
                (FlowEventCategory::Model, Some("assistant".to_string()))
            }
            "error" => (FlowEventCategory::Log, Some("stderr".to_string())),
            _ => (FlowEventCategory::Log, Some("stdout".to_string())),
        };
        let text = val
            .get("result")
            .or_else(|| val.get("text"))
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| {
                val.pointer("/delta/text")
                    .or_else(|| val.pointer("/item/text"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            })
            .or_else(|| {
                val.pointer("/message/content")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .filter(|s| !s.is_empty())
            });
        let usage = val.get("usage").map(|u| TokenUsage {
            input_tokens: u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
            output_tokens: u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
            cache_read_tokens: u
                .get("cache_read_input_tokens")
                .or_else(|| u.get("cached_tokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cache_write_tokens: u
                .get("cache_creation_input_tokens")
                .or_else(|| u.get("cache_write_tokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            reasoning_tokens: u
                .get("reasoning_tokens")
                .or_else(|| u.pointer("/output_tokens_details/reasoning_tokens"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cost_usd: val
                .get("total_cost_usd")
                .or_else(|| u.get("cost_usd"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            provider: String::new(),
            model: String::new(),
        });
        let mut ev = FlowEvent::new(
            run_id,
            Some(node_id.to_string()),
            category,
            format!("external.{}.{typ}", provider.id()),
            val.clone(),
        );
        ev.stream = stream;
        ev.span_id = val
            .get("call_id")
            .or_else(|| val.get("id"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        return (ev, text, usage);
    }

    let mut ev = FlowEvent::new(
        run_id,
        Some(node_id.to_string()),
        FlowEventCategory::Log,
        format!("external.{}.stdout", provider.id()),
        json!({ "line": line }),
    );
    ev.stream = Some("stdout".to_string());
    (ev, Some(line.to_string()), None)
}
