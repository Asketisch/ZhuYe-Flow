//! 外部 Agent CLI 资产物化（技能/规则）与 MCP 配置序列化辅助（JSON / Codex TOML）。

use std::collections::BTreeMap;
use std::path::Path;

use flow_protocol::{McpServerSpec, McpTransport, RuleSpec, SkillSpec};
use serde_json::{Map, Value, json};

use crate::HarnessError;

/// 仅保留 MCP Server 自身声明的环境变量（支持空值占位或 `${KEY}` 引用 `extra_env`），
/// 防止将整次 Run 的无关密钥泄露到每个外部 MCP 子进程。
pub(crate) fn resolve_scoped_mcp_env(
    server_env: &BTreeMap<String, String>,
    extra_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in server_env {
        let resolved = if v.is_empty() {
            extra_env.get(k).cloned().unwrap_or_default()
        } else if let Some(inner) = v.strip_prefix("${").and_then(|s| s.strip_suffix('}')) {
            extra_env.get(inner).cloned().unwrap_or_else(|| v.clone())
        } else {
            v.clone()
        };
        out.insert(k.clone(), resolved);
    }
    out
}

/// 构造 `flow-gate-mcp` 命令行参数（若存在管理决策路径则附带 `--manager-decision-file`）。
pub(crate) fn build_gate_mcp_args(
    gate_file_runtime: &str,
    vars_file_runtime: &str,
    manager_decision_file_runtime: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "--output-file".to_string(),
        gate_file_runtime.to_string(),
        "--vars-file".to_string(),
        vars_file_runtime.to_string(),
    ];
    if let Some(dec) = manager_decision_file_runtime
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--manager-decision-file".to_string());
        args.push(dec.to_string());
    }
    args
}

/// 构建标准 MCP JSON 映射（`claude_json` / Cursor / Gemini / 扩展 CLI 共用）。
pub(crate) fn build_standard_mcp_map(
    gate_cmd: &str,
    gate_args: &[String],
    mcp_servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert(
        "zhuye_flow_gate".to_string(),
        json!({ "command": gate_cmd, "args": gate_args }),
    );
    for srv in mcp_servers {
        match &srv.transport {
            McpTransport::Stdio { command, args, env } => {
                let scoped = resolve_scoped_mcp_env(env, extra_env);
                map.insert(
                    srv.key.clone(),
                    json!({
                        "command": command,
                        "args": args,
                        "env": scoped,
                    }),
                );
            }
            McpTransport::StreamableHttp { url, headers } => {
                map.insert(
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
    map
}

/// 以 `toml::Value` 安全序列化 Codex `.codex/config.toml`（禁止裸字符串拼接避免 TOML 注入）。
pub(crate) fn serialize_codex_mcp_toml(
    gate_cmd: &str,
    gate_args: &[String],
    mcp_servers: &[McpServerSpec],
    extra_env: &BTreeMap<String, String>,
) -> Result<String, HarnessError> {
    let mut servers_tbl = toml::map::Map::new();

    let mut gate_tbl = toml::map::Map::new();
    gate_tbl.insert("command".into(), toml::Value::String(gate_cmd.to_string()));
    gate_tbl.insert(
        "args".into(),
        toml::Value::Array(
            gate_args
                .iter()
                .map(|a| toml::Value::String(a.clone()))
                .collect(),
        ),
    );
    servers_tbl.insert("zhuye_flow_gate".into(), toml::Value::Table(gate_tbl));

    for srv in mcp_servers {
        let mut entry = toml::map::Map::new();
        match &srv.transport {
            McpTransport::Stdio { command, args, env } => {
                entry.insert("command".into(), toml::Value::String(command.clone()));
                entry.insert(
                    "args".into(),
                    toml::Value::Array(
                        args.iter()
                            .map(|a| toml::Value::String(a.clone()))
                            .collect(),
                    ),
                );
                let scoped = resolve_scoped_mcp_env(env, extra_env);
                if !scoped.is_empty() {
                    let mut env_tbl = toml::map::Map::new();
                    for (k, v) in scoped {
                        env_tbl.insert(k, toml::Value::String(v));
                    }
                    entry.insert("env".into(), toml::Value::Table(env_tbl));
                }
            }
            McpTransport::StreamableHttp { url, headers } => {
                entry.insert("url".into(), toml::Value::String(url.clone()));
                if !headers.is_empty() {
                    let mut h_tbl = toml::map::Map::new();
                    for (k, v) in headers {
                        h_tbl.insert(k.clone(), toml::Value::String(v.clone()));
                    }
                    entry.insert("http_headers".into(), toml::Value::Table(h_tbl));
                }
            }
        }
        servers_tbl.insert(srv.key.clone(), toml::Value::Table(entry));
    }

    let mut root = toml::map::Map::new();
    root.insert("mcp_servers".into(), toml::Value::Table(servers_tbl));
    toml::to_string_pretty(&toml::Value::Table(root))
        .map_err(|e| HarnessError::Init(format!("序列化 Codex TOML 配置失败: {e}")))
}

/// 将外部 CLI 所需的技能清单物化至私有 HOME（附带标准 YAML frontmatter），
/// 并将工程规范写入各 CLI 约定目录（`.claude/CLAUDE.md` / `.codex/AGENTS.md` / `.agents/AGENTS.md` / `.gemini/GEMINI.md`）。
pub fn materialize_cli_assets(
    isolated_home: &Path,
    skills: &[SkillSpec],
    rules: &[RuleSpec],
    role_prompt: Option<&str>,
    raw_prompt: &str,
) -> Result<String, HarnessError> {
    if !skills.is_empty() {
        for base in [
            ".claude/skills",
            ".codex/skills",
            ".agents/skills",
            ".gemini/skills",
        ] {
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
                let dir = root.join(&safe_key);
                std::fs::create_dir_all(&dir)?;
                let md = if skill.content.trim_start().starts_with("---") {
                    skill.content.clone()
                } else {
                    let desc = if skill.name.trim().is_empty() {
                        safe_key.clone()
                    } else {
                        skill.name.replace('\n', " ").replace('"', "'")
                    };
                    format!(
                        "---\nname: {safe_key}\ndescription: \"{desc}\"\n---\n\n{}\n",
                        skill.content
                    )
                };
                std::fs::write(dir.join("SKILL.md"), md)?;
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
        let (lock_hashes, _compat_issues) = crate::external::cli_compat::compute_skill_dir_lock(
            &isolated_home.join(".agents/skills"),
        );
        if !lock_hashes.is_empty()
            && let Ok(lock_json) = serde_json::to_vec_pretty(&lock_hashes)
        {
            let _ = std::fs::write(isolated_home.join(".agents/skills-lock.json"), lock_json);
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
        for rel in [
            "AGENTS.md",
            "CLAUDE.md",
            ".claude/CLAUDE.md",
            ".codex/AGENTS.md",
            ".agents/AGENTS.md",
            ".gemini/GEMINI.md",
        ] {
            let target = isolated_home.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, &rules_doc)?;
        }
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
