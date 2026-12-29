#![deny(warnings)]
//! Agent 节点运行时环境与能力（Role → RuntimeProfile → Node）确定性解析与合并。

use std::collections::BTreeMap;

use flow_protocol::{
    AgentNodeRuntimeOverride, AgentRoleSpec, AgentRuntimeProfileSpec, AssetMergeMode, SandboxSpec,
};

use crate::sandbox_policy::{apply_sandbox_patch, compute_sandbox_spec_hash};

/// 解析后的单节点生效 Agent 运行时配置。
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAgentRuntime {
    pub runtime_profile_ref: Option<String>,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub readonly: bool,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub rules: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub denied_tools: Vec<String>,
    pub enabled_plugins: Vec<String>,
    pub disabled_plugins: Vec<String>,
    pub toolhub_tools: Vec<String>,
    pub env_defaults: BTreeMap<String, String>,
    pub effective_sandbox: SandboxSpec,
    pub base_spec_hash: String,
    pub effective_spec_hash: String,
}

impl ResolvedAgentRuntime {
    /// 判断本节点的物理沙箱需求是否与工作流基础容器不同（需要派生独立槽位容器）。
    pub fn requires_dedicated_sandbox_slot(&self) -> bool {
        self.effective_spec_hash != self.base_spec_hash
    }
}

fn dedup_push(out: &mut Vec<String>, items: &[String]) {
    for raw in items {
        let s = raw.trim();
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
}

/// 按 `Inherit / Extend / Replace` 语义合并两层字符串列表。
pub fn merge_asset_list(base: &[String], overlay: &[String], mode: AssetMergeMode) -> Vec<String> {
    match mode {
        AssetMergeMode::Replace => {
            let mut out = Vec::new();
            dedup_push(&mut out, overlay);
            out
        }
        AssetMergeMode::Extend => {
            let mut out = Vec::new();
            dedup_push(&mut out, base);
            dedup_push(&mut out, overlay);
            out
        }
        AssetMergeMode::Inherit => {
            let mut out = Vec::new();
            if overlay.is_empty() {
                dedup_push(&mut out, base);
            } else {
                dedup_push(&mut out, overlay);
            }
            out
        }
    }
}

/// 按 `Role → RuntimeProfile → Node` 三层优先级合成单节点生效运行时配置与沙箱哈希。
#[allow(clippy::too_many_arguments)]
pub fn resolve_agent_runtime(
    role: Option<&AgentRoleSpec>,
    profile: Option<&AgentRuntimeProfileSpec>,
    node_override: &AgentNodeRuntimeOverride,
    node_harness: Option<&str>,
    node_model: Option<&str>,
    node_effort: Option<&str>,
    node_toolhub_tools: &[String],
    base_sandbox: &SandboxSpec,
    node_sandbox_patch: Option<&flow_protocol::SandboxOverridePatch>,
) -> ResolvedAgentRuntime {
    let pick = |opt: Option<&str>| {
        opt.map(str::trim)
            .filter(|s| !s.is_empty() && *s != "default")
            .map(ToString::to_string)
    };
    let harness = pick(node_harness)
        .or_else(|| pick(profile.and_then(|p| p.harness.as_deref())))
        .or_else(|| pick(role.and_then(|r| r.default_harness.as_deref())));
    let model = pick(node_model)
        .or_else(|| pick(profile.and_then(|p| p.model.as_deref())))
        .or_else(|| pick(role.and_then(|r| r.default_model.as_deref())));
    let effort = pick(node_effort)
        .or_else(|| pick(profile.and_then(|p| p.effort.as_deref())))
        .or_else(|| pick(role.and_then(|r| r.default_effort.as_deref())));
    let readonly = node_override
        .readonly
        .or_else(|| profile.and_then(|p| p.readonly))
        .unwrap_or_else(|| role.is_some_and(|r| r.readonly));

    let role_skills = role.map(|r| r.skills.as_slice()).unwrap_or(&[]);
    let role_mcps = role.map(|r| r.mcp_servers.as_slice()).unwrap_or(&[]);
    let role_rules = role.map(|r| r.rules.as_slice()).unwrap_or(&[]);
    let role_allow = role.map(|r| r.allowed_tools.as_slice()).unwrap_or(&[]);
    let role_deny = role.map(|r| r.denied_tools.as_slice()).unwrap_or(&[]);

    let (skills_p, mcps_p, rules_p, allow_p, deny_p) = if let Some(p) = profile {
        (
            merge_asset_list(role_skills, &p.skills, p.skills_mode),
            merge_asset_list(role_mcps, &p.mcp_servers, p.mcp_mode),
            merge_asset_list(role_rules, &p.rules, p.rules_mode),
            merge_asset_list(role_allow, &p.allowed_tools, p.tool_policy_mode),
            merge_asset_list(role_deny, &p.denied_tools, p.tool_policy_mode),
        )
    } else {
        (
            role_skills.to_vec(),
            role_mcps.to_vec(),
            role_rules.to_vec(),
            role_allow.to_vec(),
            role_deny.to_vec(),
        )
    };

    let skills = merge_asset_list(&skills_p, &node_override.skills, node_override.skills_mode);
    let mcp_servers = merge_asset_list(&mcps_p, &node_override.mcp_servers, node_override.mcp_mode);
    let rules = merge_asset_list(&rules_p, &node_override.rules, node_override.rules_mode);
    let allowed_tools = merge_asset_list(
        &allow_p,
        &node_override.allowed_tools,
        node_override.tool_policy_mode,
    );
    let denied_tools = merge_asset_list(
        &deny_p,
        &node_override.denied_tools,
        node_override.tool_policy_mode,
    );

    let mut enabled_plugins = Vec::new();
    let mut disabled_plugins = Vec::new();
    if let Some(p) = profile {
        dedup_push(&mut enabled_plugins, &p.enabled_plugins);
        dedup_push(&mut disabled_plugins, &p.disabled_plugins);
    }
    dedup_push(&mut enabled_plugins, &node_override.enabled_plugins);
    dedup_push(&mut disabled_plugins, &node_override.disabled_plugins);
    // 节点显式启用的插件优先于 profile 级禁用列表。
    disabled_plugins.retain(|d| !node_override.enabled_plugins.iter().any(|e| e == d));

    let mut toolhub_tools = Vec::new();
    if let Some(r) = role {
        dedup_push(&mut toolhub_tools, &r.toolhub_tools);
    }
    if let Some(p) = profile {
        dedup_push(&mut toolhub_tools, &p.toolhub_tools);
    }
    dedup_push(&mut toolhub_tools, node_toolhub_tools);

    let mut effective_sandbox = base_sandbox.clone();
    if let Some(p) = profile
        && let Some(ref patch) = p.sandbox
    {
        effective_sandbox = apply_sandbox_patch(&effective_sandbox, patch);
    }
    if let Some(patch) = node_sandbox_patch {
        effective_sandbox = apply_sandbox_patch(&effective_sandbox, patch);
    }
    let base_spec_hash = compute_sandbox_spec_hash(base_sandbox);
    let effective_spec_hash = compute_sandbox_spec_hash(&effective_sandbox);

    let env_defaults = profile.map(|p| p.env.clone()).unwrap_or_default();

    ResolvedAgentRuntime {
        runtime_profile_ref: node_override.runtime_profile_ref.clone(),
        harness,
        model,
        effort,
        readonly,
        skills,
        mcp_servers,
        rules,
        allowed_tools,
        denied_tools,
        enabled_plugins,
        disabled_plugins,
        toolhub_tools,
        env_defaults,
        effective_sandbox,
        base_spec_hash,
        effective_spec_hash,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::SandboxOverridePatch;

    #[test]
    fn merges_role_profile_node_with_inherit_extend_replace() {
        let role = AgentRoleSpec {
            key: "dev".into(),
            name: "Dev".into(),
            skills: vec!["base-skill".into()],
            mcp_servers: vec!["git-mcp".into()],
            allowed_tools: vec!["read".into(), "edit".into()],
            denied_tools: vec!["rm".into()],
            ..Default::default()
        };
        let profile = AgentRuntimeProfileSpec {
            key: "rust-sec".into(),
            name: "Rust Security".into(),
            skills: vec!["cargo-audit".into()],
            skills_mode: AssetMergeMode::Extend,
            mcp_servers: vec!["sec-mcp".into()],
            mcp_mode: AssetMergeMode::Replace,
            denied_tools: vec!["bash".into()],
            tool_policy_mode: AssetMergeMode::Extend,
            disabled_plugins: vec!["lsp".into()],
            sandbox: Some(SandboxOverridePatch {
                image: Some("rust:1.89-slim".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ov = AgentNodeRuntimeOverride {
            runtime_profile_ref: Some("rust-sec".into()),
            skills: vec!["clippy".into()],
            skills_mode: AssetMergeMode::Extend,
            enabled_plugins: vec!["lsp".into()],
            readonly: Some(true),
            ..Default::default()
        };
        let base_sbx = SandboxSpec::default();
        let res = resolve_agent_runtime(
            Some(&role),
            Some(&profile),
            &ov,
            None,
            None,
            None,
            &[],
            &base_sbx,
            None,
        );
        assert!(res.readonly);
        assert_eq!(res.skills, vec!["base-skill", "cargo-audit", "clippy"]);
        assert_eq!(res.mcp_servers, vec!["sec-mcp"]);
        assert_eq!(res.denied_tools, vec!["rm", "bash"]);
        assert!(res.disabled_plugins.is_empty());
        assert_eq!(res.enabled_plugins, vec!["lsp"]);
        assert!(res.requires_dedicated_sandbox_slot());
    }
}
