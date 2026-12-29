//! 凭据节点级最小权限过滤与自定义敏感输出字段收集（`allowed_node_kinds` / `allowed_executors` / `sensitive_output_fields`）。

use std::collections::BTreeMap;

use flow_protocol::NodeKind;

/// 单条凭据的节点级授权策略与额外脱敏字段列表。
#[derive(Debug, Clone, Default)]
pub struct SecretNodePolicy {
    pub allowed_node_kinds: Vec<String>,
    pub allowed_executors: Vec<String>,
    pub sensitive_output_fields: Vec<String>,
}

impl SecretNodePolicy {
    /// 判断指定节点类型与执行器是否获准注入该凭据（两列表皆空表示向后兼容允许全部）。
    pub fn allows(&self, kind: &NodeKind, exec_kind: &str) -> bool {
        let kind_label = match kind {
            NodeKind::Task { .. } => "task",
            NodeKind::Agent { .. } => "agent",
            NodeKind::Approval { .. } => "approval",
            NodeKind::Discussion { .. } => "discussion",
            NodeKind::Join => "join",
            NodeKind::SubFlow { .. } => "subflow",
        };
        if !self.allowed_node_kinds.is_empty()
            && !self
                .allowed_node_kinds
                .iter()
                .any(|k| k.eq_ignore_ascii_case(kind_label))
        {
            return false;
        }
        if !self.allowed_executors.is_empty()
            && !self
                .allowed_executors
                .iter()
                .any(|e| e.eq_ignore_ascii_case(exec_kind))
        {
            return false;
        }
        true
    }
}

/// 过滤可注入目标节点的凭据环境变量映射，并返回合并后的额外敏感输出字段列表。
pub fn filter_env_for_node(
    env: &BTreeMap<String, String>,
    policies: &BTreeMap<String, SecretNodePolicy>,
    kind: &NodeKind,
    exec_kind: &str,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut filtered = BTreeMap::new();
    let mut extra_fields = Vec::new();
    for (k, v) in env {
        if let Some(pol) = policies.get(k) {
            if !pol.allows(kind, exec_kind) {
                continue;
            }
            extra_fields.extend(pol.sensitive_output_fields.iter().cloned());
        }
        filtered.insert(k.clone(), v.clone());
    }
    (filtered, extra_fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_allowed_node_kinds_and_executors() {
        let mut env = BTreeMap::new();
        env.insert("OPEN_TOKEN".into(), "1".into());
        env.insert("GH_TOKEN".into(), "2".into());
        let mut policies = BTreeMap::new();
        policies.insert(
            "GH_TOKEN".into(),
            SecretNodePolicy {
                allowed_node_kinds: vec!["task".into()],
                allowed_executors: vec!["git".into()],
                sensitive_output_fields: vec!["private_note".into()],
            },
        );
        let http_node = NodeKind::Task {
            executor: "http".into(),
        };
        let (http_env, _) = filter_env_for_node(&env, &policies, &http_node, "http");
        assert!(http_env.contains_key("OPEN_TOKEN"));
        assert!(!http_env.contains_key("GH_TOKEN"));

        let git_node = NodeKind::Task {
            executor: "git".into(),
        };
        let (git_env, extra) = filter_env_for_node(&env, &policies, &git_node, "git");
        assert!(git_env.contains_key("GH_TOKEN"));
        assert_eq!(extra, vec!["private_note"]);
    }
}
