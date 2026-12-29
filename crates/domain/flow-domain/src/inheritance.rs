//! 工作流 `extends` 链式继承合并器。
//!
//! 严格对齐增量合并规则：支持多级链式继承与循环检测，支持 `node_overrides`、
//! `remove_nodes`、`replace_nodes`、`prepend_nodes`、`append_nodes`、`append_after`、
//! `prepend_before` 及对应的 `*_finally_nodes` 改写；同时支持 `id` 与 `id#n` 锚点。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{
    AnchoredNodeSpec, NodeExecutionPolicy, NodeKind, NodeOverridePatch, NodeSpec,
    WorkflowDeltaSpec, WorkflowIr,
};
use thiserror::Error;

/// 继承解析与合并错误。
#[derive(Debug, Error)]
pub enum InheritanceError {
    #[error("检测到工作流循环继承: {0}")]
    CircularInheritance(String),
    #[error("未找到父工作流或蓝图: {0}")]
    ParentNotFound(String),
    #[error("父工作流解析失败 ({key}): {reason}")]
    ParentLoadFailed { key: String, reason: String },
    #[error("节点覆写失败 ({node_id}): {reason}")]
    OverrideFailed { node_id: String, reason: String },
}

/// 节点替换与插入锚点匹配：支持精确 `id` 或 `id#n`（第 n 个，从 1 起）。
fn find_anchor_index(nodes: &[NodeSpec], spec: &str) -> Option<usize> {
    let trimmed = spec.trim();
    if let Some((base, num_str)) = trimmed.rsplit_once('#')
        && let Ok(nth) = num_str.parse::<usize>()
        && nth > 0
    {
        let mut count = 0usize;
        for (idx, n) in nodes.iter().enumerate() {
            if n.id == base {
                count += 1;
                if count == nth {
                    return Some(idx);
                }
            }
        }
        return None;
    }
    nodes.iter().rposition(|n| n.id == trimmed)
}

fn deep_merge_json_map(
    base: &mut BTreeMap<String, serde_json::Value>,
    patch: &BTreeMap<String, serde_json::Value>,
) {
    for (k, v) in patch {
        if let (Some(serde_json::Value::Object(existing)), serde_json::Value::Object(incoming)) =
            (base.get_mut(k), v)
        {
            for (ik, iv) in incoming {
                existing.insert(ik.clone(), iv.clone());
            }
        } else {
            base.insert(k.clone(), v.clone());
        }
    }
}

fn apply_policy_patch(
    policy: &mut NodeExecutionPolicy,
    patch: &BTreeMap<String, serde_json::Value>,
) {
    if let Some(v) = patch.get("timeout_secs").and_then(|v| v.as_u64()) {
        policy.timeout_secs = Some(v);
    }
    if let Some(v) = patch.get("max_retries").and_then(|v| v.as_u64()) {
        policy.max_retries = v as u32;
    }
    if let Some(v) = patch.get("max_reworks").and_then(|v| v.as_u64()) {
        policy.max_reworks = v as u32;
    }
    if let Some(v) = patch.get("max_runs").and_then(|v| v.as_u64()) {
        policy.max_runs = Some(v as u32);
    }
    if let Some(v) = patch.get("reject_to").and_then(|v| v.as_str()) {
        policy.reject_to = Some(v.to_string());
    }
    if let Some(arr) = patch.get("allowed_jump_targets").and_then(|v| v.as_array()) {
        policy.allowed_jump_targets = arr
            .iter()
            .filter_map(|v| v.as_str().map(ToString::to_string))
            .collect();
    }
}

fn apply_single_override(
    node: &mut NodeSpec,
    patch: &NodeOverridePatch,
) -> Result<(), InheritanceError> {
    if let Some(title) = &patch.title {
        node.title = title.clone();
    }
    if let Some(enabled) = patch.enabled {
        node.enabled = enabled;
    }
    if let Some(skip) = &patch.skip_condition {
        node.skip_condition = Some(skip.clone());
    }
    if let Some(inter) = &patch.interaction {
        node.interaction = inter.clone();
    }
    if let Some(sbx_patch) = &patch.sandbox {
        node.sandbox = Some(sbx_patch.clone());
    }
    deep_merge_json_map(&mut node.config, &patch.config);
    deep_merge_json_map(&mut node.inject_variables, &patch.inject_variables);
    apply_policy_patch(&mut node.policy, &patch.policy);

    // 若补丁声明了目标节点类型，先切换 `node.kind` 再写入该类型字段。
    if let Some(kind_name) = patch
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match kind_name {
            "task" if !matches!(node.kind, NodeKind::Task { .. }) => {
                node.kind = NodeKind::Task {
                    executor: patch
                        .executor
                        .clone()
                        .unwrap_or_else(|| "shell".to_string()),
                };
            }
            "agent" if !matches!(node.kind, NodeKind::Agent { .. }) => {
                node.kind = NodeKind::Agent {
                    role_ref: None,
                    harness: None,
                    model: None,
                    effort: None,
                    node_prompt: None,
                    verification: vec![],
                    self_loop: None,
                    toolhub_tools: vec![],
                    capability_policy: None,
                    subflow_policy: None,
                    runtime_override: Default::default(),
                };
            }
            "approval" if !matches!(node.kind, NodeKind::Approval { .. }) => {
                node.kind = NodeKind::Approval {
                    prompt: patch.title.clone().unwrap_or_else(|| node.title.clone()),
                    assignee_roles: vec![],
                    assignee_users: vec![],
                    reject_to: None,
                };
            }
            "sub_flow" | "subflow" if !matches!(node.kind, NodeKind::SubFlow { .. }) => {
                node.kind = NodeKind::SubFlow {
                    workflow_ref: String::new(),
                    version_pin: None,
                    input_mapping: BTreeMap::new(),
                    mode: Default::default(),
                    output_mapping: BTreeMap::new(),
                    on_failure: Default::default(),
                    sandbox_policy: Default::default(),
                    timeout_secs: None,
                };
            }
            "join" => node.kind = NodeKind::Join,
            "task" | "agent" | "approval" | "sub_flow" | "subflow" => {}
            other => {
                return Err(InheritanceError::OverrideFailed {
                    node_id: node.id.clone(),
                    reason: format!("不支持的节点类型覆盖 kind=`{other}`"),
                });
            }
        }
    }

    match &mut node.kind {
        NodeKind::Task { executor } => {
            if let Some(ex) = &patch.executor {
                *executor = ex.clone();
            }
        }
        NodeKind::Agent {
            role_ref,
            harness,
            model,
            effort,
            node_prompt,
            runtime_override,
            ..
        } => {
            if let Some(v) = &patch.role_ref {
                *role_ref = Some(v.clone());
            }
            if let Some(v) = &patch.harness {
                *harness = Some(v.clone());
            }
            if let Some(v) = &patch.model {
                *model = Some(v.clone());
            }
            if let Some(v) = &patch.effort {
                *effort = Some(v.clone());
            }
            if let Some(v) = &patch.node_prompt {
                *node_prompt = Some(v.clone());
            }
            if let Some(ov) = &patch.runtime_override {
                *runtime_override = ov.clone();
            }
        }
        NodeKind::Approval { .. }
        | NodeKind::SubFlow { .. }
        | NodeKind::Discussion { .. }
        | NodeKind::Join => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_node_list_delta(
    base_nodes: &[NodeSpec],
    overrides: &BTreeMap<String, NodeOverridePatch>,
    removals: &[String],
    replacements: &[AnchoredNodeSpec],
    prepends: &[NodeSpec],
    appends: &[NodeSpec],
    append_after: &[AnchoredNodeSpec],
    prepend_before: &[AnchoredNodeSpec],
) -> Result<Vec<NodeSpec>, InheritanceError> {
    let mut nodes = base_nodes.to_vec();

    // 1. 节点属性覆写（缺失锚点立即显式报错，防止静默失效）
    for (anchor, patch) in overrides {
        let idx =
            find_anchor_index(&nodes, anchor).ok_or_else(|| InheritanceError::OverrideFailed {
                node_id: anchor.clone(),
                reason: "node_overrides 锚点不存在".to_string(),
            })?;
        apply_single_override(&mut nodes[idx], patch)?;
    }

    // 2. 移除指定节点
    for rm in removals {
        let idx =
            find_anchor_index(&nodes, rm).ok_or_else(|| InheritanceError::OverrideFailed {
                node_id: rm.clone(),
                reason: "remove_nodes 锚点不存在".to_string(),
            })?;
        nodes.remove(idx);
    }

    // 3. 原位替换（允许在 Task 与 Agent 节点之间无缝切换）
    for repl in replacements {
        let idx = find_anchor_index(&nodes, &repl.anchor).ok_or_else(|| {
            InheritanceError::OverrideFailed {
                node_id: repl.anchor.clone(),
                reason: "replace_nodes 锚点不存在".to_string(),
            }
        })?;
        nodes[idx] = repl.node.clone();
    }

    // 4. 头尾追加
    let mut merged = Vec::with_capacity(prepends.len() + nodes.len() + appends.len());
    merged.extend(prepends.iter().cloned());
    merged.extend(nodes);
    merged.extend(appends.iter().cloned());

    // 5. 锚点后置插入（同锚点按配置顺序紧跟锚点后排列）
    let mut grouped_after: BTreeMap<String, Vec<NodeSpec>> = BTreeMap::new();
    let mut anchor_order: Vec<String> = Vec::new();
    for item in append_after {
        if !grouped_after.contains_key(&item.anchor) {
            anchor_order.push(item.anchor.clone());
        }
        grouped_after
            .entry(item.anchor.clone())
            .or_default()
            .push(item.node.clone());
    }
    for anchor in anchor_order {
        let idx = find_anchor_index(&merged, &anchor).ok_or_else(|| {
            InheritanceError::OverrideFailed {
                node_id: anchor.clone(),
                reason: "append_after 锚点不存在".to_string(),
            }
        })?;
        if let Some(group) = grouped_after.remove(&anchor) {
            merged.splice((idx + 1)..(idx + 1), group);
        }
    }

    // 6. 锚点前置插入
    for item in prepend_before {
        let idx = find_anchor_index(&merged, &item.anchor).ok_or_else(|| {
            InheritanceError::OverrideFailed {
                node_id: item.anchor.clone(),
                reason: "prepend_before 锚点不存在".to_string(),
            }
        })?;
        merged.insert(idx, item.node.clone());
    }

    Ok(merged)
}

/// 将已解析完成的父级 [`WorkflowIr`] 与子级增量 [`WorkflowDeltaSpec`] 合并。
pub fn merge_workflow_inheritance(
    parent: &WorkflowIr,
    delta: &WorkflowDeltaSpec,
) -> Result<WorkflowIr, InheritanceError> {
    let mut out = parent.clone();
    out.schema_version = delta
        .schema_version
        .clone()
        .unwrap_or_else(|| parent.schema_version.clone());
    out.key = delta.key.clone();
    if let Some(name) = &delta.name {
        out.name = name.clone();
    }
    if let Some(desc) = &delta.description {
        out.description = desc.clone();
    }
    out.extends = Some(delta.extends.clone());
    if let Some(meta) = &delta.metadata {
        out.metadata = meta.clone();
    }
    if !delta.requirements.is_empty() {
        out.requirements = delta.requirements.clone();
    }
    deep_merge_json_map(&mut out.defaults, &delta.defaults);
    if let Some(sandbox) = &delta.sandbox {
        out.sandbox = sandbox.clone();
    }
    if let Some(patch) = &delta.sandbox_patch {
        out.sandbox = crate::sandbox_policy::apply_sandbox_patch(&out.sandbox, patch);
    }

    out.nodes = apply_node_list_delta(
        &parent.nodes,
        &delta.node_overrides,
        &delta.remove_nodes,
        &delta.replace_nodes,
        &delta.prepend_nodes,
        &delta.append_nodes,
        &delta.append_after,
        &delta.prepend_before,
    )?;

    if !delta.edges.is_empty() {
        out.edges = delta.edges.clone();
    }

    out.finally_nodes = apply_node_list_delta(
        &parent.finally_nodes,
        &delta.finally_node_overrides,
        &delta.remove_finally_nodes,
        &delta.replace_finally_nodes,
        &delta.prepend_finally_nodes,
        &delta.append_finally_nodes,
        &[],
        &[],
    )?;

    if let Some(manager) = &delta.manager {
        out.manager = Some(manager.clone());
    }

    Ok(out)
}

/// 解析工作流继承链，循环继承时返回 [`InheritanceError::CircularInheritance`]。
pub fn resolve_inheritance_chain<F>(
    root_key: &str,
    delta: &WorkflowDeltaSpec,
    loader: &mut F,
) -> Result<WorkflowIr, InheritanceError>
where
    F: FnMut(&str) -> Result<Option<flow_protocol::WorkflowTomlDocument>, String>,
{
    let mut visited = BTreeSet::new();
    visited.insert(root_key.to_string());
    let parent = resolve_recursive(&delta.extends, &mut visited, loader)?;
    merge_workflow_inheritance(&parent, delta)
}

fn resolve_recursive<F>(
    key: &str,
    visited: &mut BTreeSet<String>,
    loader: &mut F,
) -> Result<WorkflowIr, InheritanceError>
where
    F: FnMut(&str) -> Result<Option<flow_protocol::WorkflowTomlDocument>, String>,
{
    if !visited.insert(key.to_string()) {
        return Err(InheritanceError::CircularInheritance(key.to_string()));
    }
    let doc = loader(key)
        .map_err(|reason| InheritanceError::ParentLoadFailed {
            key: key.to_string(),
            reason,
        })?
        .ok_or_else(|| InheritanceError::ParentNotFound(key.to_string()))?;

    let resolved = match doc {
        flow_protocol::WorkflowTomlDocument::Full(ir) => {
            if let Some(parent_ref) = &ir.extends {
                let _ = resolve_recursive(parent_ref, visited, loader)?;
            }
            ir
        }
        flow_protocol::WorkflowTomlDocument::Delta(d) => {
            let parent = resolve_recursive(&d.extends, visited, loader)?;
            merge_workflow_inheritance(&parent, &d)?
        }
    };
    visited.remove(key);
    Ok(resolved)
}

#[cfg(test)]
#[path = "inheritance_tests.rs"]
mod tests;
