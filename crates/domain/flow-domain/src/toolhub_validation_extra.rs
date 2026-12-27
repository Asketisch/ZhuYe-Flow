//! ToolHub 扩展校验：WASM 产物路径安全检查与预检扫描（从 `toolhub_validation.rs` 拆分以控制单文件长度）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use flow_protocol::{NodeKind, PreflightIssue, ToolHubSpec, WorkflowIr};
use minijinja::{Environment, UndefinedBehavior};

/// 校验 WASM `artifact_uri`：允许受控 `local://` URI，或不含绝对路径/父目录穿越的相对路径。
pub fn validate_wasm_artifact_uri(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("WASM 工具必须指定 artifact_uri".to_string());
    }
    if trimmed.contains('\\') || trimmed.chars().any(char::is_control) {
        return Err(format!("WASM artifact_uri `{trimmed}` 包含非法字符"));
    }
    if let Some(rest) = trimmed.strip_prefix("local://") {
        let path_part = rest.trim_start_matches('/');
        if path_part.is_empty() {
            return Err("WASM local:// artifact_uri 路径不能为空".to_string());
        }
        let p = Path::new(path_part);
        if p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(format!(
                "WASM local:// artifact_uri 禁止路径穿越: `{trimmed}`"
            ));
        }
        return Ok(());
    }
    if trimmed.contains("://") {
        return Err(format!(
            "WASM artifact_uri 仅允许受控相对路径或 local:// 协议: `{trimmed}`"
        ));
    }
    let p = Path::new(trimmed);
    if p.is_absolute()
        || p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "WASM artifact_uri 禁止绝对路径或 `..` 目录穿越: `{trimmed}`"
        ));
    }
    Ok(())
}

/// 递归校验 JSON 值内所有字符串字段的严格 Jinja 模板语法。
pub(crate) fn validate_json_jinja_templates(
    field_prefix: &str,
    value: &serde_json::Value,
    errors: &mut Vec<String>,
) {
    match value {
        serde_json::Value::String(s) => {
            if (s.contains("{{") || s.contains("{%") || s.contains("{#"))
                && let Err(e) = validate_strict_jinja_syntax(field_prefix, s)
            {
                errors.push(e);
            }
        }
        serde_json::Value::Array(arr) => {
            for (i, item) in arr.iter().enumerate() {
                validate_json_jinja_templates(&format!("{field_prefix}[{i}]"), item, errors);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                validate_json_jinja_templates(&format!("{field_prefix}.{k}"), v, errors);
            }
        }
        _ => {}
    }
}

fn validate_strict_jinja_syntax(field: &str, tmpl: &str) -> Result<(), String> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.template_from_str(tmpl)
        .map(|_| ())
        .map_err(|e| format!("字段 `{field}` 模板语法错误: {e}"))
}

/// 预检工作流显式引用的 ToolHub 工具与凭据是否就绪（含 `Agent` 节点绑定的工具凭据核查）。
pub fn check_toolhub_preflight(
    ir: &WorkflowIr,
    available_tools: &BTreeMap<String, ToolHubSpec>,
    available_credentials: &BTreeSet<String>,
) -> Vec<PreflightIssue> {
    let mut issues = Vec::new();
    for node in ir
        .nodes
        .iter()
        .chain(ir.finally_nodes.iter())
        .filter(|n| n.enabled)
    {
        match &node.kind {
            NodeKind::Task { executor } if executor == "toolhub" => {
                if let Some(key) = node
                    .config
                    .get("tool_key")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains("{{"))
                {
                    if let Some(spec) = available_tools.get(key) {
                        check_required_secrets(
                            &node.id,
                            key,
                            spec,
                            available_credentials,
                            &mut issues,
                        );
                    } else {
                        issues.push(PreflightIssue::simple(
                            "error",
                            key.to_string(),
                            Some(node.id.clone()),
                            format!(
                                "节点 '{}' 引用的 ToolHub 工具 '{key}' 未在项目/平台目录中发布",
                                node.id
                            ),
                        ));
                    }
                }
            }
            NodeKind::Agent { toolhub_tools, .. } => {
                for sel in toolhub_tools {
                    let s = sel.trim();
                    if s.is_empty() || s == "*" || s.starts_with("tag:") {
                        continue;
                    }
                    let key = s.split('@').next().unwrap_or(s).trim();
                    if let Some(spec) = available_tools.get(key) {
                        check_required_secrets(
                            &node.id,
                            key,
                            spec,
                            available_credentials,
                            &mut issues,
                        );
                    } else {
                        issues.push(PreflightIssue::simple(
                            "warning",
                            key.to_string(),
                            Some(node.id.clone()),
                            format!(
                                "Agent 节点 '{}' 显式引用的 ToolHub 工具 '{key}' 尚未发布",
                                node.id
                            ),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    issues
}

fn check_required_secrets(
    node_id: &str,
    key: &str,
    spec: &ToolHubSpec,
    available_credentials: &BTreeSet<String>,
    issues: &mut Vec<PreflightIssue>,
) {
    for sec in &spec.required_secrets {
        if !available_credentials.contains(sec) {
            issues.push(PreflightIssue::simple(
                "warning",
                sec.clone(),
                Some(node_id.to_string()),
                format!("ToolHub 工具 '{key}' 声明的凭据 '{sec}' 未在当前可用凭据中命中"),
            ));
        }
    }
}
