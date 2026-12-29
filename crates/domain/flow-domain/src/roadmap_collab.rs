//! P1 协作与编排领域纯逻辑：双授权交集、增量图补丁、路由角色指纹与反向引用抽取。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{
    EdgeCondition, GraphPatchOp, NodeKind, OMITTED_SCRIPT_PLACEHOLDER, ParsedEntityRef, WorkflowIr,
};
use sha2::{Digest, Sha256};

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 双授权交集校验：Agent 受指派执行时，实际可用范围 = 触发人权限 ∩ 角色允许范围。
pub fn intersect_actor_scopes(user_scopes: &[String], role_scopes: &[String]) -> Vec<String> {
    let user_set: BTreeSet<&str> = user_scopes.iter().map(String::as_str).collect();
    if user_set.contains("*") {
        let mut out: Vec<String> = role_scopes.to_vec();
        out.sort();
        out.dedup();
        return out;
    }
    let role_set: BTreeSet<&str> = role_scopes.iter().map(String::as_str).collect();
    if role_set.contains("*") {
        let mut out: Vec<String> = user_scopes.to_vec();
        out.sort();
        out.dedup();
        return out;
    }
    user_set
        .intersection(&role_set)
        .map(|s| (*s).to_string())
        .collect()
}

/// 原子应用一组增量图编排操作，遇到长脚本省略占位符时保留原值，防止误删手写逻辑。
pub fn apply_graph_patch_ops(
    base: &WorkflowIr,
    ops: &[GraphPatchOp],
) -> Result<(WorkflowIr, usize), String> {
    let mut next = base.clone();
    let mut applied = 0usize;
    for op in ops {
        match op {
            GraphPatchOp::AddNode { node } => {
                if next.nodes.iter().any(|n| n.id == node.id)
                    || next.finally_nodes.iter().any(|n| n.id == node.id)
                {
                    return Err(format!("节点 ID '{}' 已存在，无法重复添加", node.id));
                }
                next.nodes.push((**node).clone());
                applied += 1;
            }
            GraphPatchOp::UpdateNode {
                node_id,
                title,
                node_prompt,
                model,
                role_ref,
                enabled,
            } => {
                let target = next
                    .nodes
                    .iter_mut()
                    .chain(next.finally_nodes.iter_mut())
                    .find(|n| n.id == *node_id)
                    .ok_or_else(|| format!("节点 '{node_id}' 不存在"))?;
                if let Some(t) = title {
                    target.title = t.clone();
                }
                let has_agent_patch =
                    node_prompt.is_some() || model.is_some() || role_ref.is_some();
                if let NodeKind::Agent {
                    node_prompt: ref mut dst_prompt,
                    model: ref mut dst_model,
                    role_ref: ref mut dst_role,
                    ..
                } = target.kind
                {
                    if let Some(p) = node_prompt
                        && p != OMITTED_SCRIPT_PLACEHOLDER
                    {
                        *dst_prompt = Some(p.clone());
                    }
                    if let Some(m) = model {
                        *dst_model = Some(m.clone());
                    }
                    if let Some(r) = role_ref {
                        *dst_role = Some(r.clone());
                    }
                } else if has_agent_patch {
                    return Err(format!(
                        "节点 '{node_id}' 非 Agent 类型，无法更新 Agent 专属字段"
                    ));
                }
                if let Some(en) = enabled {
                    target.enabled = *en;
                }
                applied += 1;
            }
            GraphPatchOp::RemoveNode { node_id } => {
                let before = next.nodes.len() + next.finally_nodes.len();
                next.nodes.retain(|n| n.id != *node_id);
                next.finally_nodes.retain(|n| n.id != *node_id);
                if next.nodes.len() + next.finally_nodes.len() == before {
                    return Err(format!("节点 '{node_id}' 不存在"));
                }
                next.edges
                    .retain(|e| e.source != *node_id && e.target != *node_id);
                // 同步清理悬空的打回与跳转目标，防止图补丁产生失效引用。
                for n in next.nodes.iter_mut().chain(next.finally_nodes.iter_mut()) {
                    if let NodeKind::Approval { reject_to, .. } = &mut n.kind
                        && reject_to.as_deref() == Some(node_id.as_str())
                    {
                        *reject_to = None;
                    }
                    if n.policy.reject_to.as_deref() == Some(node_id.as_str()) {
                        n.policy.reject_to = None;
                    }
                }
                applied += 1;
            }
            GraphPatchOp::AddEdge { edge } => {
                if !next.nodes.iter().any(|n| n.id == edge.source)
                    || !next.nodes.iter().any(|n| n.id == edge.target)
                {
                    return Err(format!("边端点不存在: {} -> {}", edge.source, edge.target));
                }
                // 按源、目标及条件联合去重，允许同一对节点挂载多条并行条件边。
                if !next.edges.iter().any(|e| {
                    e.source == edge.source
                        && e.target == edge.target
                        && e.condition == edge.condition
                }) {
                    next.edges.push(edge.clone());
                    applied += 1;
                }
            }
            GraphPatchOp::RemoveEdge { source, target } => {
                let before = next.edges.len();
                next.edges
                    .retain(|e| !(e.source == *source && e.target == *target));
                if next.edges.len() < before {
                    applied += 1;
                }
            }
            GraphPatchOp::UpdateMetadata { metadata } => {
                next.metadata = metadata.clone();
                applied += 1;
            }
        }
    }
    Ok((next, applied))
}

/// 为携带 `artifact_pointer` / `route_label` 路由条件的节点计算角色定义指纹，防止漂移后静默重放。
pub fn compute_routing_role_fingerprints(
    ir: &WorkflowIr,
    role_definitions: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let routing_sources: BTreeSet<&str> = ir
        .edges
        .iter()
        .filter(|e| {
            matches!(
                e.condition,
                EdgeCondition::ArtifactPointer { .. } | EdgeCondition::RouteLabel { .. }
            )
        })
        .map(|e| e.source.as_str())
        .collect();

    let mut out = BTreeMap::new();
    for node in &ir.nodes {
        if !routing_sources.contains(node.id.as_str()) {
            continue;
        }
        let NodeKind::Agent {
            role_ref: Some(role_key),
            ..
        } = &node.kind
        else {
            continue;
        };
        if let Some(def) = role_definitions.get(role_key) {
            let mut hasher = Sha256::new();
            hasher.update(role_key.as_bytes());
            hasher.update(b":");
            hasher.update(def.as_bytes());
            out.insert(node.id.clone(), to_hex(hasher.finalize().as_slice()));
        }
    }
    out
}

/// 检查当前角色指纹相对 Run 快照是否发生漂移（目标角色被删除或缺失一律视为漂移，fail-closed）。
pub fn detect_routing_role_drift(
    snapshot: &BTreeMap<String, String>,
    current: &BTreeMap<String, String>,
) -> Vec<String> {
    snapshot
        .iter()
        .filter_map(|(node_id, old_fp)| match current.get(node_id) {
            Some(cur_fp) if cur_fp == old_fp => None,
            _ => Some(node_id.clone()),
        })
        .collect()
}

fn is_ref_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn is_boundary_before(text: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    text[..idx].chars().next_back().is_none_or(|c| {
        c.is_whitespace() || matches!(c, '(' | '[' | '（' | ',' | '，' | ';' | '；')
    })
}

/// 从 Markdown 文本中提取 `#seq`、`wf:key`、`run:id`、`sbx:id`、`@role` 等跨实体引用（无正则回溯风险）。
pub fn extract_entity_references(markdown: &str) -> Vec<ParsedEntityRef> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push_ref = |dst_type: &str, dst_id: String, start: usize, end: usize| {
        let key = (dst_type.to_string(), dst_id.clone());
        if seen.insert(key) {
            out.push(ParsedEntityRef {
                dst_type: dst_type.to_string(),
                dst_id,
                excerpt: slice_excerpt(markdown, start, end),
            });
        }
    };

    for (idx, ch) in markdown.char_indices() {
        if !is_boundary_before(markdown, idx) {
            continue;
        }
        let rest = &markdown[idx + ch.len_utf8()..];
        if ch == '#' {
            let digits: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .take(7)
                .collect();
            if !digits.is_empty() {
                push_ref("issue", digits.clone(), idx, idx + 1 + digits.len());
            }
        } else if ch == '@' {
            let name: String = rest
                .chars()
                .take_while(|c| is_ref_ident_char(*c))
                .take(41)
                .collect();
            if name.len() >= 2 && name.starts_with(|c: char| c.is_ascii_alphabetic()) {
                push_ref("agent_role", name.clone(), idx, idx + 1 + name.len());
            }
        }
    }

    for (prefix, dst_type, min_len) in [
        ("wf:", "workflow", 2usize),
        ("run:", "run", 8usize),
        ("sbx:", "sandbox", 4usize),
    ] {
        let mut search_from = 0;
        while let Some(rel) = markdown[search_from..].find(prefix) {
            let abs = search_from + rel;
            let val_start = abs + prefix.len();
            let val: String = markdown[val_start..]
                .chars()
                .take_while(|c| is_ref_ident_char(*c))
                .take(64)
                .collect();
            if is_boundary_before(markdown, abs) && val.len() >= min_len {
                push_ref(dst_type, val.clone(), abs, val_start + val.len());
            }
            search_from = val_start + val.len();
        }
    }
    out
}

fn slice_excerpt(text: &str, start: usize, end: usize) -> String {
    let mut lo = start.saturating_sub(20);
    while lo > 0 && !text.is_char_boundary(lo) {
        lo -= 1;
    }
    let mut hi = (end + 20).min(text.len());
    while hi < text.len() && !text.is_char_boundary(hi) {
        hi += 1;
    }
    text[lo..hi].replace('\n', " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::{EdgeSpec, NodeSpec};

    fn mk_agent_node(
        id: &str,
        title: &str,
        role_ref: Option<&str>,
        prompt: Option<&str>,
    ) -> NodeSpec {
        NodeSpec {
            id: id.to_string(),
            title: title.to_string(),
            kind: NodeKind::Agent {
                role_ref: role_ref.map(ToString::to_string),
                harness: None,
                model: None,
                effort: None,
                node_prompt: prompt.map(ToString::to_string),
                verification: Vec::new(),
                self_loop: None,
                toolhub_tools: Vec::new(),
                capability_policy: None,
                subflow_policy: None,
                runtime_override: Default::default(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: Vec::new(),
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        }
    }

    fn sample_ir() -> WorkflowIr {
        WorkflowIr {
            schema_version: "v1".to_string(),
            key: "demo".to_string(),
            name: "Demo".to_string(),
            description: String::new(),
            extends: None,
            metadata: Default::default(),
            requirements: Vec::new(),
            defaults: BTreeMap::new(),
            sandbox: Default::default(),
            nodes: vec![
                mk_agent_node("plan", "规划", Some("architect"), Some("keep-me-script")),
                mk_agent_node("code", "编码", None, None),
            ],
            edges: vec![EdgeSpec {
                id: Some("e1".to_string()),
                source: "plan".to_string(),
                target: "code".to_string(),
                condition: EdgeCondition::RouteLabel {
                    values: vec!["ok".to_string()],
                },
            }],
            finally_nodes: Vec::new(),
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        }
    }

    #[test]
    fn double_auth_intersection_and_wildcard_work() {
        let user = vec!["repo:a".to_string(), "kb:1".to_string()];
        let role = vec!["repo:a".to_string(), "secret:x".to_string()];
        assert_eq!(intersect_actor_scopes(&user, &role), vec!["repo:a"]);
        assert_eq!(intersect_actor_scopes(&["*".to_string()], &role).len(), 2);
    }

    #[test]
    fn graph_patch_ops_preserve_omitted_prompt_and_detect_role_drift() {
        let ir = sample_ir();
        let ops = vec![GraphPatchOp::UpdateNode {
            node_id: "plan".to_string(),
            title: Some("架构规划".to_string()),
            node_prompt: Some(OMITTED_SCRIPT_PLACEHOLDER.to_string()),
            model: None,
            role_ref: None,
            enabled: None,
        }];
        let (patched, count) = apply_graph_patch_ops(&ir, &ops).unwrap();
        assert_eq!(count, 1);
        assert_eq!(patched.nodes[0].title, "架构规划");
        match &patched.nodes[0].kind {
            NodeKind::Agent { node_prompt, .. } => {
                assert_eq!(node_prompt.as_deref(), Some("keep-me-script"));
            }
            _ => panic!("expected agent node"),
        }

        let fp_old = compute_routing_role_fingerprints(
            &patched,
            &BTreeMap::from([("architect".to_string(), "v1".to_string())]),
        );
        let fp_new = compute_routing_role_fingerprints(
            &patched,
            &BTreeMap::from([("architect".to_string(), "v2".to_string())]),
        );
        assert_eq!(detect_routing_role_drift(&fp_old, &fp_new), vec!["plan"]);
    }

    #[test]
    fn extracts_cross_entity_references_without_duplicates() {
        let refs = extract_entity_references(
            "修复 #42 并对比 #42，参考 wf:bugfix-flow 与 run:abcd1234，请 @coder 跟进 sbx:dev1",
        );
        let keys: BTreeSet<(String, String)> =
            refs.into_iter().map(|r| (r.dst_type, r.dst_id)).collect();
        assert!(keys.contains(&("issue".to_string(), "42".to_string())));
        assert!(keys.contains(&("workflow".to_string(), "bugfix-flow".to_string())));
        assert!(keys.contains(&("run".to_string(), "abcd1234".to_string())));
        assert!(keys.contains(&("agent_role".to_string(), "coder".to_string())));
        assert!(keys.contains(&("sandbox".to_string(), "dev1".to_string())));
    }
}
