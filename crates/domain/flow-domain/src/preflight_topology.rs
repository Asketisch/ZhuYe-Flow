//! 工作流拓扑与模板引用的结构化预检规则（产出可点击定位的 `node_id` / `code` / `field_path`）。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{NodeKind, PreflightIssue, WorkflowIr};
use serde_json::Value;

/// 检查孤立节点、重名产物输出与 `nodes.<id>.` 模板引用合法性。
pub fn check_topology_and_template_refs(ir: &WorkflowIr, issues: &mut Vec<PreflightIssue>) {
    let edges = crate::graph::resolve_effective_edges(ir);
    let enabled_ids: BTreeSet<&str> = ir
        .nodes
        .iter()
        .filter(|n| n.enabled)
        .map(|n| n.id.as_str())
        .collect();
    let all_ids: BTreeSet<&str> = ir.nodes.iter().map(|n| n.id.as_str()).collect();

    // 1. 多节点流程下检测孤立节点（入度为 0 且出度为 0）
    if enabled_ids.len() > 1 {
        let mut connected = BTreeSet::new();
        for e in &edges {
            if enabled_ids.contains(e.source.as_str()) && enabled_ids.contains(e.target.as_str()) {
                connected.insert(e.source.as_str());
                connected.insert(e.target.as_str());
            }
        }
        for node in ir.nodes.iter().filter(|n| n.enabled) {
            if !connected.contains(node.id.as_str()) {
                issues.push(PreflightIssue {
                    severity: "warning".to_string(),
                    key: node.id.clone(),
                    node_id: Some(node.id.clone()),
                    code: Some("orphan_node".to_string()),
                    field_path: Some("edges".to_string()),
                    message: format!("节点 '{}' 未与任何启用节点相连（孤立节点）", node.id),
                });
            }
        }
    }

    // 2. 同一节点内重名产物输出检测
    for node in ir.nodes.iter().chain(ir.finally_nodes.iter()) {
        if !node.enabled {
            continue;
        }
        let mut seen = BTreeSet::new();
        for art in &node.artifact_outputs {
            let name = art.name.trim();
            if !name.is_empty() && !seen.insert(name.to_string()) {
                issues.push(PreflightIssue {
                    severity: "warning".to_string(),
                    key: name.to_string(),
                    node_id: Some(node.id.clone()),
                    code: Some("duplicate_artifact".to_string()),
                    field_path: Some("artifact_outputs".to_string()),
                    message: format!("节点 '{}' 存在重复声明的产物输出名 '{name}'", node.id),
                });
            }
        }
    }

    // 3. 扫描模板中的 `nodes.<ref_id>.` 引用，核验目标存在且属于拓扑前置节点
    for node in &ir.nodes {
        if !node.enabled {
            continue;
        }
        let preds = crate::graph_jump::compute_predecessors(ir, &node.id);
        let mut texts: Vec<(&str, String)> = Vec::new();
        if let Some(cond) = &node.skip_condition {
            texts.push(("skip_condition", cond.clone()));
        }
        if let NodeKind::Agent {
            node_prompt: Some(p),
            ..
        } = &node.kind
        {
            texts.push(("node_prompt", p.clone()));
        }
        collect_json_strings("config", &node.config, &mut texts);
        collect_json_strings("inject_variables", &node.inject_variables, &mut texts);

        let mut reported = BTreeSet::new();
        for (field_path, text) in texts {
            for ref_id in extract_node_refs_in_templates(&text) {
                if !reported.insert((field_path.to_string(), ref_id.clone())) {
                    continue;
                }
                if !all_ids.contains(ref_id.as_str()) {
                    issues.push(PreflightIssue {
                        severity: "error".to_string(),
                        key: format!("nodes.{ref_id}"),
                        node_id: Some(node.id.clone()),
                        code: Some("unknown_template_node".to_string()),
                        field_path: Some(field_path.to_string()),
                        message: format!(
                            "节点 '{}' 的 {field_path} 引用了不存在的节点输出 `nodes.{ref_id}`",
                            node.id
                        ),
                    });
                } else if ref_id != node.id && !preds.contains_key(&ref_id) {
                    issues.push(PreflightIssue {
                        severity: "warning".to_string(),
                        key: format!("nodes.{ref_id}"),
                        node_id: Some(node.id.clone()),
                        code: Some("non_predecessor_template_node".to_string()),
                        field_path: Some(field_path.to_string()),
                        message: format!(
                            "节点 '{}' 的 {field_path} 引用了非拓扑前置节点 `nodes.{ref_id}`，严格模式下可能因未定义失败",
                            node.id
                        ),
                    });
                }
            }
        }
    }
}

fn collect_json_strings(
    prefix: &str,
    map: &BTreeMap<String, Value>,
    out: &mut Vec<(&'static str, String)>,
) {
    let field: &'static str = if prefix == "config" {
        "config"
    } else {
        "inject_variables"
    };
    for v in map.values() {
        walk_json_strings(v, field, out);
    }
}

fn walk_json_strings(val: &Value, field: &'static str, out: &mut Vec<(&'static str, String)>) {
    match val {
        Value::String(s) if s.contains("nodes.") => out.push((field, s.clone())),
        Value::Array(arr) => {
            for item in arr {
                walk_json_strings(item, field, out);
            }
        }
        Value::Object(obj) => {
            for v in obj.values() {
                walk_json_strings(v, field, out);
            }
        }
        _ => {}
    }
}

/// 从 Jinja 模板字符串中提取 `nodes.<id>` 节点标识（仅匹配 `{{ ... }}` / `{% ... %}` 片段或 `skip_condition`）。
pub fn extract_node_refs_in_templates(text: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let bytes = text.as_bytes();
    let marker = b"nodes.";
    let mut i = 0;
    while i + marker.len() < bytes.len() {
        if &bytes[i..i + marker.len()] == marker {
            // 避免把 `my_nodes.foo` 误判为 `nodes.foo`
            let prev_is_ident = i > 0 && is_ident_char(bytes[i - 1]);
            if !prev_is_ident {
                let start = i + marker.len();
                let mut end = start;
                while end < bytes.len() && is_node_id_char(bytes[end]) {
                    end += 1;
                }
                if end > start {
                    let id = &text[start..end];
                    if !refs.iter().any(|r| r == id) {
                        refs.push(id.to_string());
                    }
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    refs
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_node_id_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

#[cfg(test)]
mod tests {
    use flow_protocol::{EdgeSpec, SandboxSpec, WorkflowMetadata};

    use super::*;

    fn agent_node(id: &str, prompt: &str) -> flow_protocol::NodeSpec {
        flow_protocol::NodeSpec {
            id: id.to_string(),
            title: id.to_string(),
            kind: NodeKind::Agent {
                role_ref: None,
                harness: Some("mock".to_string()),
                model: None,
                effort: None,
                node_prompt: Some(prompt.to_string()),
                verification: vec![],
                self_loop: None,
                toolhub_tools: vec![],
                capability_policy: None,
                subflow_policy: None,
                runtime_override: Default::default(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        }
    }

    #[test]
    fn catches_orphan_and_unknown_node_template_ref() {
        let ir = WorkflowIr {
            schema_version: "v1".to_string(),
            key: "topo".to_string(),
            name: "Topo".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            requirements: vec![],
            defaults: BTreeMap::new(),
            sandbox: SandboxSpec::default(),
            nodes: vec![
                agent_node("a", "hello"),
                agent_node("b", "use {{ nodes.ghost.summary }} and {{ my_nodes.safe }}"),
                agent_node("orphan", "alone"),
            ],
            edges: vec![EdgeSpec {
                id: None,
                source: "a".to_string(),
                target: "b".to_string(),
                condition: flow_protocol::EdgeCondition::OnSuccess,
            }],
            finally_nodes: vec![],
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        };
        let mut issues = Vec::new();
        check_topology_and_template_refs(&ir, &mut issues);
        assert!(
            issues
                .iter()
                .any(|i| i.code.as_deref() == Some("orphan_node")
                    && i.node_id.as_deref() == Some("orphan"))
        );
        assert!(
            issues
                .iter()
                .any(|i| i.code.as_deref() == Some("unknown_template_node")
                    && i.key == "nodes.ghost")
        );
        assert!(!issues.iter().any(|i| i.key == "nodes.safe"));
    }
}
