#![deny(warnings)]
//! 通用子工作流调用守卫（环检测、嵌套深度、白名单、预算与保留变量隔离）。

use std::collections::BTreeSet;

use flow_protocol::{DynamicSubflowPayload, SubflowInvocationPolicy};
use serde_json::{Value, json};

/// 记录父子调用链工作流 key 列表的内部保留变量键（用于跨 Run 环检测）。
pub const SUBFLOW_CHAIN_VAR: &str = "_subflow_chain";
/// 记录当前子工作流嵌套深度的内部保留变量键。
pub const SUBFLOW_DEPTH_VAR: &str = "_subflow_depth";
/// 平台默认最大子工作流嵌套深度硬上限。
pub const HARD_MAX_SUBFLOW_DEPTH: u8 = 8;

/// 子工作流调用守卫检查输入。
pub struct SubflowGuardInput<'a> {
    /// 生效的动态调用策略。
    pub policy: &'a SubflowInvocationPolicy,
    /// 调用请求载荷。
    pub request: &'a DynamicSubflowPayload,
    /// 当前父工作流自身 key。
    pub current_workflow_key: &'a str,
    /// 祖先调用链（从根 Run 到当前父 Run 的 workflow key 列表）。
    pub ancestor_chain: &'a [String],
    /// 当前父 Run 的嵌套深度（根 Run 为 0）。
    pub current_depth: u8,
    /// 当前父 Run 已经发起过的动态/挂起子工作流次数。
    pub existing_invocations_in_run: u32,
}

/// 子工作流调用守卫判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubflowGuardOutcome {
    Allow,
    Reject(String),
}

/// 从父 Run `variables` 中提取祖先工作流调用链。
pub fn extract_subflow_chain(
    variables: &std::collections::BTreeMap<String, Value>,
    current_workflow_key: &str,
) -> Vec<String> {
    let mut chain: Vec<String> = variables
        .get(SUBFLOW_CHAIN_VAR)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if !current_workflow_key.trim().is_empty()
        && chain.last().map(String::as_str) != Some(current_workflow_key.trim())
    {
        chain.push(current_workflow_key.trim().to_string());
    }
    chain
}

/// 从父 Run `variables` 中提取当前子工作流嵌套深度。
pub fn extract_subflow_depth(
    variables: &std::collections::BTreeMap<String, Value>,
    fallback_depth: u8,
) -> u8 {
    variables
        .get(SUBFLOW_DEPTH_VAR)
        .and_then(Value::as_u64)
        .and_then(|v| u8::try_from(v).ok())
        .map_or(fallback_depth, |d| d.max(fallback_depth))
}

/// 为子 Run 构造注入了调用链与深度守卫标记的初始变量对象。
pub fn build_child_guard_vars(
    parent_chain: &[String],
    parent_workflow_key: &str,
    child_workflow_key: &str,
    parent_depth: u8,
) -> serde_json::Map<String, Value> {
    let mut next_chain: Vec<String> = parent_chain.to_vec();
    let pk = parent_workflow_key.trim();
    if !pk.is_empty() && next_chain.last().map(String::as_str) != Some(pk) {
        next_chain.push(pk.to_string());
    }
    let ck = child_workflow_key.trim();
    if !ck.is_empty() {
        next_chain.push(ck.to_string());
    }
    let mut out = serde_json::Map::new();
    out.insert(SUBFLOW_CHAIN_VAR.to_string(), json!(next_chain));
    out.insert(
        SUBFLOW_DEPTH_VAR.to_string(),
        json!(parent_depth.saturating_add(1)),
    );
    out
}

/// 剥离外部/模型试图伪造的内部保留变量键（防止绕过调用链与深度守卫）。
pub fn strip_reserved_subflow_vars(
    inputs: &std::collections::BTreeMap<String, Value>,
) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (k, v) in inputs {
        if matches!(
            k.as_str(),
            SUBFLOW_CHAIN_VAR | SUBFLOW_DEPTH_VAR | "_capability_forge_guard"
        ) {
            continue;
        }
        out.insert(k.clone(), v.clone());
    }
    out
}

/// 校验动态子工作流调用请求是否满足策略、白名单、预算、深度与无环约束。
pub fn evaluate_subflow_invocation_guard(input: &SubflowGuardInput<'_>) -> SubflowGuardOutcome {
    if !input.policy.enabled {
        return SubflowGuardOutcome::Reject(
            "当前节点与工作流均未启用动态子工作流调用策略（subflow_policy.enabled = false）"
                .to_string(),
        );
    }
    let target = input.request.workflow_ref.trim();
    if target.is_empty() {
        return SubflowGuardOutcome::Reject("子工作流 workflow_ref 不能为空".to_string());
    }

    let max_depth = input.policy.max_depth.min(HARD_MAX_SUBFLOW_DEPTH);
    if input.current_depth >= max_depth {
        return SubflowGuardOutcome::Reject(format!(
            "子工作流嵌套深度已达上限（depth={}/{max_depth}）",
            input.current_depth
        ));
    }

    if input.policy.max_invocations_per_run > 0
        && input.existing_invocations_in_run >= input.policy.max_invocations_per_run
    {
        return SubflowGuardOutcome::Reject(format!(
            "当前 Run 动态子工作流调用次数已达预算上限（{}/{}）",
            input.existing_invocations_in_run, input.policy.max_invocations_per_run
        ));
    }

    if !input.policy.allowed_subflows.is_empty() {
        let allowed: BTreeSet<&str> = input
            .policy
            .allowed_subflows
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if !allowed.contains(target) {
            return SubflowGuardOutcome::Reject(format!(
                "子工作流 `{target}` 不在 allowed_subflows 白名单中"
            ));
        }
    }

    if target == input.current_workflow_key.trim()
        || input.ancestor_chain.iter().any(|k| k.trim() == target)
    {
        return SubflowGuardOutcome::Reject(format!(
            "检测到子工作流递归调用环: `{target}` 已在祖先调用链 {:?} 中",
            input.ancestor_chain
        ));
    }

    SubflowGuardOutcome::Allow
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(target: &str) -> DynamicSubflowPayload {
        DynamicSubflowPayload {
            workflow_ref: target.to_string(),
            version_pin: None,
            inputs: Default::default(),
            wait_and_resume: Some(true),
            on_failure: None,
            sandbox_policy: None,
            output_mapping: Default::default(),
            reason: None,
        }
    }

    #[test]
    fn guard_rejects_disabled_cycle_depth_budget_and_allowlist() {
        let disabled = SubflowInvocationPolicy::default();
        assert!(matches!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &disabled,
                request: &req("child-wf"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["parent-wf".to_string()],
                current_depth: 0,
                existing_invocations_in_run: 0,
            }),
            SubflowGuardOutcome::Reject(_)
        ));

        let enabled = SubflowInvocationPolicy {
            enabled: true,
            allowed_subflows: vec!["child-a".to_string()],
            max_invocations_per_run: 2,
            default_wait_and_resume: true,
            max_depth: 3,
        };
        assert_eq!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &enabled,
                request: &req("child-a"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["root".to_string(), "parent-wf".to_string()],
                current_depth: 1,
                existing_invocations_in_run: 1,
            }),
            SubflowGuardOutcome::Allow
        );
        assert!(matches!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &enabled,
                request: &req("child-b"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["parent-wf".to_string()],
                current_depth: 0,
                existing_invocations_in_run: 0,
            }),
            SubflowGuardOutcome::Reject(_)
        ));
        assert!(matches!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &enabled,
                request: &req("root"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["root".to_string(), "parent-wf".to_string()],
                current_depth: 1,
                existing_invocations_in_run: 0,
            }),
            SubflowGuardOutcome::Reject(_)
        ));
        assert!(matches!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &enabled,
                request: &req("child-a"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["parent-wf".to_string()],
                current_depth: 3,
                existing_invocations_in_run: 0,
            }),
            SubflowGuardOutcome::Reject(_)
        ));
        assert!(matches!(
            evaluate_subflow_invocation_guard(&SubflowGuardInput {
                policy: &enabled,
                request: &req("child-a"),
                current_workflow_key: "parent-wf",
                ancestor_chain: &["parent-wf".to_string()],
                current_depth: 0,
                existing_invocations_in_run: 2,
            }),
            SubflowGuardOutcome::Reject(_)
        ));
    }

    #[test]
    fn strips_reserved_vars_and_builds_chain() {
        let mut raw = std::collections::BTreeMap::new();
        raw.insert(SUBFLOW_CHAIN_VAR.to_string(), json!(["fake"]));
        raw.insert(SUBFLOW_DEPTH_VAR.to_string(), json!(0));
        raw.insert("_capability_forge_guard".to_string(), json!(true));
        raw.insert("foo".to_string(), json!("bar"));
        let stripped = strip_reserved_subflow_vars(&raw);
        assert_eq!(stripped.len(), 1);
        assert_eq!(stripped.get("foo"), Some(&json!("bar")));

        let guard = build_child_guard_vars(&["root".to_string()], "mid", "leaf", 1);
        assert_eq!(
            guard.get(SUBFLOW_CHAIN_VAR),
            Some(&json!(["root", "mid", "leaf"]))
        );
        assert_eq!(guard.get(SUBFLOW_DEPTH_VAR), Some(&json!(2)));
    }
}
