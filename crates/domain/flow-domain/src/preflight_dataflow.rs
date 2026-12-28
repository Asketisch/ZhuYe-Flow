//! 全路径数据流静态校验与严格值解析辅助。
//!
//! 补齐 `preflight_topology` 仅检查“是否存在任意前置节点”的盲区：
//! 在剔除返工回边后的首轮 DAG 上执行前向数据流交集分析，若下游模板引用了
//! 仅在部分条件分支上才会执行的 `nodes.<id>`，则提前报告可定位的预检告警。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{PreflightIssue, WorkflowIr};
use serde_json::Value;

use crate::preflight_topology::extract_node_refs_in_templates;

/// 对工作流首轮 DAG 执行全路径必达分析，检测条件分支不对称的 `nodes.<id>` 引用。
pub fn check_all_path_dataflow(ir: &WorkflowIr, issues: &mut Vec<PreflightIssue>) {
    let edges = crate::graph::resolve_effective_edges(ir);
    let enabled_ids: BTreeSet<&str> = ir
        .nodes
        .iter()
        .filter(|n| n.enabled)
        .map(|n| n.id.as_str())
        .collect();
    if enabled_ids.is_empty() {
        return;
    }

    // 构建首轮前向 DAG：排除失败补偿边与 DFS 回边（返工环），避免将环回路径误算为首轮必达。
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in &enabled_ids {
        adj.insert(*id, Vec::new());
    }
    for e in &edges {
        if matches!(e.condition, flow_protocol::EdgeCondition::OnFailure) {
            continue;
        }
        if enabled_ids.contains(e.source.as_str())
            && enabled_ids.contains(e.target.as_str())
            && e.source != e.target
        {
            adj.entry(e.source.as_str())
                .or_default()
                .push(e.target.as_str());
        }
    }
    let back_edges = find_back_edges(&enabled_ids, &adj);

    let mut incoming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in &enabled_ids {
        incoming.insert(*id, Vec::new());
    }
    for (src, targets) in &adj {
        for tgt in targets {
            if back_edges.contains(&(*src, *tgt)) {
                continue;
            }
            incoming.entry(*tgt).or_default().push(*src);
        }
    }

    // 使用迭代不动点求每个节点的 must-have 前驱集合（所有入边路径的交集）。
    let mut must_before: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut may_before: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for id in &enabled_ids {
        if incoming.get(id).is_some_and(Vec::is_empty) {
            must_before.insert(*id, BTreeSet::new());
            may_before.insert(*id, BTreeSet::new());
        } else {
            must_before.insert(*id, enabled_ids.clone());
            may_before.insert(*id, BTreeSet::new());
        }
    }

    let max_iters = enabled_ids.len().saturating_mul(2).max(1);
    for _ in 0..max_iters {
        let mut changed = false;
        for id in &enabled_ids {
            let preds = &incoming[id];
            if preds.is_empty() {
                continue;
            }
            let mut new_may = BTreeSet::new();
            let mut new_must: Option<BTreeSet<&str>> = None;
            for p in preds {
                let mut avail_via_p = must_before[p].clone();
                avail_via_p.insert(*p);
                let mut may_via_p = may_before[p].clone();
                may_via_p.insert(*p);
                new_may.extend(may_via_p);
                new_must = Some(match new_must {
                    None => avail_via_p,
                    Some(acc) => acc.intersection(&avail_via_p).copied().collect(),
                });
            }
            let next_must = new_must.unwrap_or_default();
            if next_must != must_before[id] {
                must_before.insert(*id, next_must);
                changed = true;
            }
            if new_may != may_before[id] {
                may_before.insert(*id, new_may);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    for node in ir.nodes.iter().filter(|n| n.enabled) {
        let must = &must_before[node.id.as_str()];
        let may = &may_before[node.id.as_str()];
        let mut texts = Vec::new();
        for v in node.config.values() {
            collect_strings(v, &mut texts);
        }
        for v in node.inject_variables.values() {
            collect_strings(v, &mut texts);
        }
        if let flow_protocol::NodeKind::Agent {
            node_prompt: Some(p),
            ..
        } = &node.kind
        {
            texts.push(p.clone());
        }
        let mut seen = BTreeSet::new();
        for text in texts {
            for ref_id in extract_node_refs_in_templates(&text) {
                if ref_id == node.id || !enabled_ids.contains(ref_id.as_str()) {
                    continue;
                }
                if !seen.insert(ref_id.clone()) {
                    continue;
                }
                // 仅当 ref_id 位于部分路径（may 包含但 must 不包含）时触发条件分支告警；
                // 完全不可达的引用已由 `preflight_topology` 负责报出。
                if may.contains(ref_id.as_str()) && !must.contains(ref_id.as_str()) {
                    issues.push(PreflightIssue {
                        severity: "warning".to_string(),
                        key: format!("nodes.{ref_id}"),
                        node_id: Some(node.id.clone()),
                        code: Some("conditional_branch_template_ref".to_string()),
                        field_path: Some("config".to_string()),
                        message: format!(
                            "节点 '{}' 引用了 `nodes.{ref_id}`，但该前置节点并非在所有入边路径上都必达；严格模板模式下可能因未定义失败",
                            node.id
                        ),
                    });
                }
            }
        }
    }
}

fn find_back_edges<'a>(
    nodes: &BTreeSet<&'a str>,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
) -> BTreeSet<(&'a str, &'a str)> {
    let mut visited = BTreeSet::new();
    let mut on_stack = BTreeSet::new();
    let mut back = BTreeSet::new();
    for &n in nodes {
        if !visited.contains(n) {
            dfs_back_edges(n, adj, &mut visited, &mut on_stack, &mut back);
        }
    }
    back
}

fn dfs_back_edges<'a>(
    u: &'a str,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
    visited: &mut BTreeSet<&'a str>,
    on_stack: &mut BTreeSet<&'a str>,
    back: &mut BTreeSet<(&'a str, &'a str)>,
) {
    visited.insert(u);
    on_stack.insert(u);
    if let Some(targets) = adj.get(u) {
        for &v in targets {
            if on_stack.contains(v) {
                back.insert((u, v));
            } else if !visited.contains(v) {
                dfs_back_edges(v, adj, visited, on_stack, back);
            }
        }
    }
    on_stack.remove(u);
}

fn collect_strings(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => out.push(s.clone()),
        Value::Array(arr) => {
            for v in arr {
                collect_strings(v, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_strings(v, out);
            }
        }
        _ => {}
    }
}

/// 严格解析十进制数值（拒绝 `0x1A`、`NaN`、`Infinity` 或前导加号等宽松格式）。
pub fn strict_parse_decimal(raw: &str, require_int: bool) -> Result<f64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("数值不能为空".to_string());
    }
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let mut dot_seen = false;
    let mut digits = 0usize;
    for b in unsigned.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' && !dot_seen && !require_int {
            dot_seen = true;
        } else {
            return Err(format!("非法十进制数值 `{s}`"));
        }
    }
    if digits == 0 || unsigned.starts_with('.') || unsigned.ends_with('.') {
        return Err(format!("非法十进制数值 `{s}`"));
    }
    let num: f64 = s.parse().map_err(|_| format!("数值解析失败 `{s}`"))?;
    if !num.is_finite() {
        return Err(format!("数值超出有限范围 `{s}`"));
    }
    if require_int && num.fract() != 0.0 {
        return Err(format!("期望整数但收到 `{s}`"));
    }
    Ok(num)
}

/// 严格要求值为 JSON 数组（拒绝把裸字符串隐式包装为单元素列表）。
pub fn strict_require_array<'a>(val: &'a Value, field_name: &str) -> Result<&'a [Value], String> {
    val.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("字段 `{field_name}` 必须为 JSON 数组"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::{EdgeSpec, NodeKind, NodeSpec};
    use serde_json::json;

    fn join_node(id: &str, note: Option<&str>) -> NodeSpec {
        let mut config = BTreeMap::new();
        if let Some(n) = note {
            config.insert("note".to_string(), json!(n));
        }
        NodeSpec {
            id: id.into(),
            title: id.into(),
            kind: NodeKind::Join,
            enabled: true,
            config,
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
    fn flags_template_ref_not_guaranteed_on_all_paths() {
        let toml_src = r#"
schema_version = "v1"
key = "branch_df"
name = "Branch Dataflow"

[[nodes]]
id = "placeholder"
title = "Placeholder"
kind = "join"
"#;
        let mut ir = crate::toml_codec::resolve_and_validate_toml(toml_src, &mut |_| Ok(None))
            .expect("base ir");
        ir.nodes = vec![
            join_node("start", None),
            join_node("branch_a", None),
            join_node("branch_b", None),
            join_node(
                "merge",
                Some("{{ nodes.start.output }} / {{ nodes.branch_a.output }}"),
            ),
        ];
        ir.edges = vec![
            EdgeSpec {
                id: None,
                source: "start".into(),
                target: "branch_a".into(),
                condition: Default::default(),
            },
            EdgeSpec {
                id: None,
                source: "start".into(),
                target: "branch_b".into(),
                condition: Default::default(),
            },
            EdgeSpec {
                id: None,
                source: "branch_a".into(),
                target: "merge".into(),
                condition: Default::default(),
            },
            EdgeSpec {
                id: None,
                source: "branch_b".into(),
                target: "merge".into(),
                condition: Default::default(),
            },
        ];
        let mut issues = Vec::new();
        check_all_path_dataflow(&ir, &mut issues);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].code.as_deref(),
            Some("conditional_branch_template_ref")
        );
        assert_eq!(issues[0].key, "nodes.branch_a");
    }

    #[test]
    fn strict_parsers_reject_hex_float_and_scalar_list() {
        assert_eq!(strict_parse_decimal("42", true).unwrap(), 42.0);
        assert_eq!(strict_parse_decimal("-3.25", false).unwrap(), -3.25);
        assert!(strict_parse_decimal("0x1A", true).is_err());
        assert!(strict_parse_decimal("2.5", true).is_err());
        assert!(strict_parse_decimal("NaN", false).is_err());
        assert!(strict_require_array(&json!("solo"), "items").is_err());
        assert_eq!(
            strict_require_array(&json!(["a"]), "items").unwrap().len(),
            1
        );
    }
}
