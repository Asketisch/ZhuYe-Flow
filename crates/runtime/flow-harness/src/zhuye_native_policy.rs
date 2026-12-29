#![deny(warnings)]
//! `ZhuYe` 原生 Harness 系统提示词装配与工具/插件策略过滤辅助。

use std::collections::HashSet;

use flow_protocol::AgentRoleSpec;
use zhuye::Zhuye;

use crate::HarnessInvocation;

/// 工作流节点执行期间默认禁用的上游交互/自驱后台插件（保留 `plan-mode` 以支撑只读模式拦截）。
pub(crate) const NON_NODE_DISABLED_PLUGINS: &[&str] = &[
    "goal-mode",
    "goal-queue",
    "workflow-dag",
    "arena",
    "btw",
    "skill-curator",
    "notes-recall",
];

/// 受保护的平台运行时宿主工具（禁止被用户工具策略裁剪）。
pub(crate) const PROTECTED_RUNTIME_TOOLS: &[&str] = &[
    "submit_gate_result",
    "workflow_get_var",
    "submit_manager_decision",
    "toolhub_search",
    "request_capability_extension",
    "invoke_subworkflow",
    "convene_tool_council",
];

/// 装配角色设定、强制规范、只读限制与节点任务正文。
pub(crate) fn compose_system_prompt(inv: &HarnessInvocation) -> String {
    let mut sections = Vec::new();
    if let Some(role) = &inv.role
        && !role.prompt.trim().is_empty()
    {
        sections.push(format!(
            "# 角色设定 ({})\n{}",
            role.name,
            role.prompt.trim()
        ));
    }
    if !inv.rules.is_empty() {
        let mut sorted = inv.rules.clone();
        sorted.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.key.cmp(&b.key)));
        let mut rule_blocks = Vec::with_capacity(sorted.len());
        for rl in &sorted {
            if rl.content.trim().is_empty() {
                rule_blocks.push(format!("- {}: {}", rl.name, rl.description));
            } else {
                rule_blocks.push(format!(
                    "## {} ({})\n{}",
                    rl.name,
                    rl.key,
                    rl.content.trim()
                ));
            }
        }
        sections.push(format!("# 强制工程规范\n{}", rule_blocks.join("\n\n")));
    } else if let Some(role) = &inv.role
        && !role.rules.is_empty()
    {
        sections.push(format!("# 强制规范\n- {}", role.rules.join("\n- ")));
    }
    if inv.readonly {
        sections.push(
            "# 权限限制\n当前节点运行在严格只读模式，严禁修改任何工作区文件或执行写入类操作。"
                .to_string(),
        );
    }
    if sections.is_empty() {
        inv.prompt.clone()
    } else {
        format!("{}\n\n# 节点任务\n{}", sections.join("\n\n"), inv.prompt)
    }
}

#[cfg(test)]
pub(crate) fn apply_tool_policy(
    agent: &Zhuye,
    role: Option<&AgentRoleSpec>,
    readonly: bool,
) -> Vec<String> {
    let allow = role.map(|r| r.allowed_tools.as_slice()).unwrap_or(&[]);
    let deny = role.map(|r| r.denied_tools.as_slice()).unwrap_or(&[]);
    apply_tool_policy_with(agent, role, readonly, allow, deny)
}

/// 按节点/运行时配置/角色生效的允许与拒绝列表及只读模式裁剪工具注册表，返回保留清单。
pub(crate) fn apply_tool_policy_with(
    agent: &Zhuye,
    role: Option<&AgentRoleSpec>,
    readonly: bool,
    allowed_override: &[String],
    denied_override: &[String],
) -> Vec<String> {
    let tools = agent.thread().tools();
    let protected: HashSet<&'static str> = PROTECTED_RUNTIME_TOOLS.iter().copied().collect();
    // 只读节点下禁止 Agent 调用 Plan 切换/写入工具，避免自行退出 PlanMode 解除写拦截。
    let readonly_blocked: HashSet<&'static str> = ["EnterPlanMode", "ExitPlanMode", "PlanWrite"]
        .into_iter()
        .collect();
    let allowed: HashSet<&str> = allowed_override.iter().map(String::as_str).collect();
    let denied: HashSet<&str> = denied_override.iter().map(String::as_str).collect();
    let effective_readonly = readonly || role.is_some_and(|r| r.readonly);

    let names = tools.list();
    let mut retained = Vec::new();
    for name in names {
        if protected.contains(name.as_str()) {
            retained.push(name);
            continue;
        }
        let mut remove = denied.contains(name.as_str());
        if !allowed.is_empty() && !allowed.contains(name.as_str()) {
            remove = true;
        }
        if !remove && effective_readonly {
            let is_ro = !readonly_blocked.contains(name.as_str())
                && tools.get(&name).is_some_and(|t| t.is_read_only());
            if !is_ro {
                remove = true;
            }
        }
        if remove {
            tools.unregister(&name);
        } else {
            retained.push(name);
        }
    }
    retained
}
