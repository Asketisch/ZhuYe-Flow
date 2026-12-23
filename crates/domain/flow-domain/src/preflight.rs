//! 工作流启动前预检（Preflight）：在创建 Run 之前发现缺失角色、Harness、凭据或沙盒配置。

use std::collections::BTreeSet;

use flow_protocol::{NodeKind, PreflightIssue, PreflightReport, SandboxMode, WorkflowIr};

/// 执行工作流启动前预检（不检查持久化沙盒目录时使用）。
pub fn run_preflight(
    ir: &WorkflowIr,
    available_roles: &BTreeSet<String>,
    available_harnesses: &BTreeSet<String>,
    available_credentials: &BTreeSet<String>,
) -> PreflightReport {
    run_preflight_with_sandboxes(
        ir,
        available_roles,
        available_harnesses,
        available_credentials,
        None,
    )
}

/// 执行工作流启动前预检（含常驻沙盒与即用即销毁种子母版检查）。
pub fn run_preflight_with_sandboxes(
    ir: &WorkflowIr,
    available_roles: &BTreeSet<String>,
    available_harnesses: &BTreeSet<String>,
    available_credentials: &BTreeSet<String>,
    available_persistent_sandboxes: Option<&BTreeSet<String>>,
) -> PreflightReport {
    let mut issues = Vec::new();

    if let Err(err) = crate::sandbox_policy::validate_sandbox_spec(&ir.sandbox, false) {
        issues.push(PreflightIssue {
            severity: "error".to_string(),
            key: if ir.sandbox.driver.is_empty() {
                "sandbox".to_string()
            } else {
                ir.sandbox.driver.clone()
            },
            node_id: None,
            message: err,
        });
    }
    for cred_name in ir.sandbox.env.secret_refs.values() {
        if !available_credentials.contains(cred_name) {
            issues.push(PreflightIssue {
                severity: "warning".to_string(),
                key: cred_name.clone(),
                node_id: None,
                message: format!("沙箱环境变量引用的凭据 '{cred_name}' 未在当前可用凭据中命中"),
            });
        }
    }
    for node in ir.nodes.iter().filter(|n| n.enabled) {
        if let Some(patch) = &node.sandbox {
            if let Err(err) =
                crate::sandbox_policy::validate_sandbox_override(&ir.sandbox, patch, false)
            {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: "node.sandbox".to_string(),
                    node_id: Some(node.id.clone()),
                    message: err,
                });
            }
            for cred_name in patch.env.secret_refs.values() {
                if !available_credentials.contains(cred_name) {
                    issues.push(PreflightIssue {
                        severity: "warning".to_string(),
                        key: cred_name.clone(),
                        node_id: Some(node.id.clone()),
                        message: format!(
                            "节点 '{}' 沙箱覆写引用的凭据 '{cred_name}' 未在可用凭据中命中",
                            node.id
                        ),
                    });
                }
            }
        }
    }

    if let Some(sbx_ref) = ir
        .sandbox
        .sandbox_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(known) = available_persistent_sandboxes
        && !known.contains(sbx_ref)
    {
        match ir.sandbox.mode {
            SandboxMode::Persistent => {
                issues.push(PreflightIssue {
                    severity: "warning".to_string(),
                    key: sbx_ref.to_string(),
                    node_id: None,
                    message: format!(
                        "常驻沙盒 '{sbx_ref}' 尚未建置，触发 Run 时将自动按默认配置初始化"
                    ),
                });
            }
            SandboxMode::Ephemeral => {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: sbx_ref.to_string(),
                    node_id: None,
                    message: format!("即用即销毁沙盒指定的种子母版常驻沙盒 '{sbx_ref}' 不存在"),
                });
            }
        }
    }

    for req in &ir.requirements {
        if !available_credentials.contains(&req.key) {
            issues.push(PreflightIssue {
                severity: "error".to_string(),
                key: req.key.clone(),
                node_id: req.node_id.clone(),
                message: format!("缺少必要凭据或依赖 '{}': {}", req.label, req.key),
            });
        }
    }

    for node in &ir.nodes {
        if !node.enabled {
            continue;
        }
        if let NodeKind::Agent {
            role_ref, harness, ..
        } = &node.kind
        {
            if let Some(role) = role_ref
                && !available_roles.contains(role)
            {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: role.clone(),
                    node_id: Some(node.id.clone()),
                    message: format!("节点 '{}' 引用的角色 '{}' 不存在", node.id, role),
                });
            }
            if let Some(h) = harness
                && !available_harnesses.contains(h)
            {
                issues.push(PreflightIssue {
                    severity: "error".to_string(),
                    key: h.clone(),
                    node_id: Some(node.id.clone()),
                    message: format!("节点 '{}' 指定的 Harness '{}' 未注册", node.id, h),
                });
            }
        }
    }

    if let Some(mgr) = ir.manager.as_ref().filter(|m| m.enabled) {
        if let Some(role) = mgr.role_ref.as_deref().filter(|s| !s.trim().is_empty())
            && !available_roles.contains(role)
        {
            issues.push(PreflightIssue {
                severity: "error".to_string(),
                key: role.to_string(),
                node_id: Some(crate::manager_policy::MANAGER_NODE_ID.to_string()),
                message: format!("管理 Agent 引用的角色 '{role}' 不存在"),
            });
        }
        if let Some(h) = mgr.harness.as_deref().filter(|s| !s.trim().is_empty())
            && !available_harnesses.contains(h)
        {
            issues.push(PreflightIssue {
                severity: "error".to_string(),
                key: h.to_string(),
                node_id: Some(crate::manager_policy::MANAGER_NODE_ID.to_string()),
                message: format!("管理 Agent 指定的 Harness '{h}' 未注册"),
            });
        }
    }

    let has_error = issues.iter().any(|i| i.severity == "error");
    PreflightReport {
        ready: !has_error,
        issues,
    }
}

/// 扩展工作流预检输入上下文（包含资产明细与代码仓库列表）。
pub struct ExtendedPreflightInput<'a> {
    pub ir: &'a WorkflowIr,
    pub available_roles: &'a BTreeSet<String>,
    pub role_skills: &'a std::collections::BTreeMap<String, Vec<String>>,
    pub role_mcps: &'a std::collections::BTreeMap<String, Vec<String>>,
    pub role_rules: &'a std::collections::BTreeMap<String, Vec<String>>,
    pub available_skills: &'a BTreeSet<String>,
    pub available_mcps: &'a BTreeSet<String>,
    pub available_rules: &'a BTreeSet<String>,
    pub available_harnesses: &'a BTreeSet<String>,
    pub available_credentials: &'a BTreeSet<String>,
    pub available_persistent_sandboxes: Option<&'a BTreeSet<String>>,
    pub available_repositories: Option<&'a BTreeSet<String>>,
}

/// 全量启动前预检：除基础角色/沙盒/凭据外，一并核查技能、MCP、规则与仓库绑定。
pub fn run_preflight_extended(input: ExtendedPreflightInput<'_>) -> PreflightReport {
    let mut report = run_preflight_with_sandboxes(
        input.ir,
        input.available_roles,
        input.available_harnesses,
        input.available_credentials,
        input.available_persistent_sandboxes,
    );

    for node in &input.ir.nodes {
        if !node.enabled {
            continue;
        }
        if let NodeKind::Agent {
            role_ref: Some(role_key),
            ..
        } = &node.kind
        {
            if let Some(sks) = input.role_skills.get(role_key) {
                for sk in sks {
                    if !input.available_skills.contains(sk) {
                        report.issues.push(PreflightIssue {
                            severity: "error".to_string(),
                            key: sk.clone(),
                            node_id: Some(node.id.clone()),
                            message: format!(
                                "节点 '{}' 角色 '{}' 依赖的技能 '{}' 不存在",
                                node.id, role_key, sk
                            ),
                        });
                    }
                }
            }
            if let Some(mcps) = input.role_mcps.get(role_key) {
                for mk in mcps {
                    if !input.available_mcps.contains(mk) {
                        report.issues.push(PreflightIssue {
                            severity: "error".to_string(),
                            key: mk.clone(),
                            node_id: Some(node.id.clone()),
                            message: format!(
                                "节点 '{}' 角色 '{}' 依赖的 MCP '{}' 不存在",
                                node.id, role_key, mk
                            ),
                        });
                    }
                }
            }
            if let Some(rules) = input.role_rules.get(role_key) {
                for rk in rules {
                    if !input.available_rules.contains(rk) {
                        report.issues.push(PreflightIssue {
                            severity: "warning".to_string(),
                            key: rk.clone(),
                            node_id: Some(node.id.clone()),
                            message: format!(
                                "节点 '{}' 角色 '{}' 引用的规则 '{}' 未在目录中注册（将作为内联文本提示）",
                                node.id, role_key, rk
                            ),
                        });
                    }
                }
            }
        }
    }

    if let Some(mgr) = input.ir.manager.as_ref().filter(|m| m.enabled)
        && let Some(role_key) = mgr.role_ref.as_deref().filter(|s| !s.trim().is_empty())
    {
        if let Some(sks) = input.role_skills.get(role_key) {
            for sk in sks {
                if !input.available_skills.contains(sk) {
                    report.issues.push(PreflightIssue {
                        severity: "error".to_string(),
                        key: sk.clone(),
                        node_id: Some(crate::manager_policy::MANAGER_NODE_ID.to_string()),
                        message: format!("管理 Agent 角色 '{role_key}' 依赖的技能 '{sk}' 不存在"),
                    });
                }
            }
        }
        if let Some(mcps) = input.role_mcps.get(role_key) {
            for mk in mcps {
                if !input.available_mcps.contains(mk) {
                    report.issues.push(PreflightIssue {
                        severity: "error".to_string(),
                        key: mk.clone(),
                        node_id: Some(crate::manager_policy::MANAGER_NODE_ID.to_string()),
                        message: format!("管理 Agent 角色 '{role_key}' 依赖的 MCP '{mk}' 不存在"),
                    });
                }
            }
        }
        if let Some(rules) = input.role_rules.get(role_key) {
            for rk in rules {
                if !input.available_rules.contains(rk) {
                    report.issues.push(PreflightIssue {
                        severity: "warning".to_string(),
                        key: rk.clone(),
                        node_id: Some(crate::manager_policy::MANAGER_NODE_ID.to_string()),
                        message: format!(
                            "管理 Agent 角色 '{role_key}' 引用的规则 '{rk}' 未在目录中注册（将作为内联文本提示）"
                        ),
                    });
                }
            }
        }
    }

    if let Some(repo_ref) = input
        .ir
        .metadata
        .repository_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(repos) = input.available_repositories
        && !repos.contains(repo_ref)
    {
        report.issues.push(PreflightIssue {
            severity: "error".to_string(),
            key: repo_ref.to_string(),
            node_id: None,
            message: format!("工作流绑定的代码仓库 '{}' 不存在", repo_ref),
        });
    }

    report.ready = !report.issues.iter().any(|i| i.severity == "error");
    report
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use flow_protocol::{SandboxSpec, WorkflowMetadata};

    use super::*;

    fn empty_ir(sandbox: SandboxSpec) -> WorkflowIr {
        WorkflowIr {
            schema_version: "v1".to_string(),
            key: "preflight-test".to_string(),
            name: "Preflight".to_string(),
            description: String::new(),
            extends: None,
            metadata: WorkflowMetadata::default(),
            requirements: vec![],
            defaults: BTreeMap::new(),
            sandbox,
            nodes: vec![],
            edges: vec![],
            finally_nodes: vec![],
            manager: None,
        }
    }

    #[test]
    fn ephemeral_missing_seed_sandbox_blocks_preflight() {
        let ir = empty_ir(SandboxSpec {
            mode: SandboxMode::Ephemeral,
            sandbox_ref: Some("missing-seed".to_string()),
            ..Default::default()
        });
        let known = BTreeSet::from(["default".to_string()]);
        let report = run_preflight_with_sandboxes(
            &ir,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            Some(&known),
        );
        assert!(!report.ready);
        assert!(report.issues.iter().any(|i| i.severity == "error"));
    }

    #[test]
    fn persistent_missing_sandbox_emits_warning_only() {
        let ir = empty_ir(SandboxSpec {
            mode: SandboxMode::Persistent,
            sandbox_ref: Some("dev-box".to_string()),
            ..Default::default()
        });
        let known = BTreeSet::new();
        let report = run_preflight_with_sandboxes(
            &ir,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            Some(&known),
        );
        assert!(report.ready);
        assert_eq!(report.issues[0].severity, "warning");
    }

    #[test]
    fn extended_preflight_catches_missing_repo_rule_and_skill() {
        let mut ir = empty_ir(SandboxSpec::default());
        ir.metadata.repository_ref = Some("missing-repo".to_string());
        ir.nodes.push(flow_protocol::NodeSpec {
            id: "dev".to_string(),
            title: "Dev".to_string(),
            kind: NodeKind::Agent {
                role_ref: Some("coder".to_string()),
                node_prompt: Some("do it".to_string()),
                harness: None,
                model: None,
                effort: None,
                verification: vec![],
                self_loop: Default::default(),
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
        });

        let roles = BTreeSet::from(["coder".to_string()]);
        let role_skills =
            BTreeMap::from([("coder".to_string(), vec!["missing-skill".to_string()])]);
        let role_mcps = BTreeMap::new();
        let role_rules = BTreeMap::from([("coder".to_string(), vec!["missing-rule".to_string()])]);
        let empty = BTreeSet::new();
        let repos = BTreeSet::from(["main-repo".to_string()]);

        let report = run_preflight_extended(ExtendedPreflightInput {
            ir: &ir,
            available_roles: &roles,
            role_skills: &role_skills,
            role_mcps: &role_mcps,
            role_rules: &role_rules,
            available_skills: &empty,
            available_mcps: &empty,
            available_rules: &empty,
            available_harnesses: &empty,
            available_credentials: &empty,
            available_persistent_sandboxes: None,
            available_repositories: Some(&repos),
        });
        assert!(!report.ready);
        assert!(report.issues.iter().any(|i| i.key == "missing-repo"));
        assert!(report.issues.iter().any(|i| i.key == "missing-skill"));
        assert!(report.issues.iter().any(|i| i.key == "missing-rule"));
    }

    #[test]
    fn enabled_manager_preflight_checks_role_and_harness() {
        let mut ir = empty_ir(SandboxSpec::default());
        ir.manager = Some(flow_protocol::WorkflowManagerSpec {
            enabled: true,
            role_ref: Some("missing-mgr-role".to_string()),
            harness: Some("missing-harness".to_string()),
            ..Default::default()
        });
        let report = run_preflight_with_sandboxes(
            &ir,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            None,
        );
        assert!(!report.ready);
        assert!(report.issues.iter().any(|i| i.key == "missing-mgr-role"));
        assert!(report.issues.iter().any(|i| i.key == "missing-harness"));
    }
}
