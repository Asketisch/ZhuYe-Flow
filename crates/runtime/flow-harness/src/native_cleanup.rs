#![deny(warnings)]
//! `ZhuYe` 原生会话收尾清理与错误详情格式化（从 `zhuye_native.rs` 拆分以维持 ≤ 500 行预算）。

use std::path::Path;

use flow_protocol::SkillSpec;
use zhuye::Zhuye;
use zhuye_protocol::ErrorEvent;
use zhuye_sanitize::redact_string;

use crate::HarnessError;

/// 将节点冻结的技能清单物化到临时技能目录。
pub(crate) async fn materialize_skills(
    skills: &[SkillSpec],
    dir: &Path,
) -> Result<bool, HarnessError> {
    if skills.is_empty() {
        return Ok(false);
    }
    for skill in skills {
        let safe_key: String = skill
            .key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let skill_dir = dir.join(&safe_key);
        tokio::fs::create_dir_all(&skill_dir).await?;
        let md = if skill.content.trim_start().starts_with("---") {
            skill.content.clone()
        } else {
            let desc = if skill.name.trim().is_empty() {
                safe_key.clone()
            } else {
                skill.name.replace('\n', " ").replace('"', "'")
            };
            format!(
                "---\nname: {safe_key}\ndescription: \"{desc}\"\n---\n\n{}\n",
                skill.content
            )
        };
        tokio::fs::write(skill_dir.join("SKILL.md"), md).await?;
        for (rel, body) in &skill.files {
            if let Ok(clean_rel) = flow_domain::validate_workspace_rel_path(rel, false) {
                let target = skill_dir.join(clean_rel);
                if let Some(parent) = target.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(target, body.as_bytes()).await?;
            }
        }
    }
    Ok(true)
}

/// 主动打破 `AgentConfig -> plugin/tool/hook -> CoreExtensionHostBridge -> AgentConfig` 强引用环。
///
/// 修复原因/依据：实测 E2E 压测在 `ulimit -n 1024` 下连续执行约 100 次原生 Agent 后触发
/// `Too many open files (os error 24)`；`/proc/<pid>/fd` 显示大量 `audit.jsonl`、
/// `rollout.db*`、`.jsonl` 与 `traces/*` 句柄滞留。根因为 `CoreExtensionHostBridge` 强持有
/// `AgentConfig` 与 `ToolRegistry`，而内置插件注册的处理器/工具/监听器又被 `AgentConfig` 持有。
/// 会话关机后清空所有公开回调槽位并注销工具/钩子，使所有文件句柄立即归还操作系统。
pub(crate) fn cleanup_agent_thread(agent: &Zhuye) {
    let thread = agent.thread();
    thread.plugin_prompt_sections_handle().write().clear();
    thread.plugin_traffic_transforms_handle().write().clear();
    thread.plugin_prompt_transforms_handle().write().clear();
    thread.plugin_tool_spec_transforms_handle().write().clear();
    thread.plugin_post_tool_settlements_handle().write().clear();
    thread.plugin_op_handlers_handle().write().clear();
    thread.plugin_state_snapshots_handle().write().clear();
    thread.plugin_mode_listeners_handle().write().clear();
    thread.plugin_interrupt_listeners_handle().write().clear();
    thread.plugin_turn_listeners_handle().write().clear();
    thread.turn_lifecycle_hooks_handle().write().clear();
    *thread.commands_rescanner_handle().write() = None;

    let tools = thread.tools();
    for name in tools.list() {
        tools.unregister(&name);
    }

    let hooks = thread.hook_engine();
    for name in hooks.hook_names() {
        hooks.unregister(&name);
    }
}

/// 将上游 `EventMsg::Error` 格式化为包含错误码与 `tried` 凭据失败摘要的脱敏文本。
///
/// 修复原因/依据：上游 `ALL_CREDENTIALS_EXHAUSTED` 错误消息默认仅为
/// `all credentials exhausted (1 tried)`，丢弃了 `details.tried[].outcome`（如 `auth`、
/// `quota_exhausted`、`context_too_long`），导致引擎无法识别不可重试错误而空转重试。
pub(crate) fn format_zhuye_error_event(err: &ErrorEvent) -> String {
    let base = if err.code.trim().is_empty() {
        err.message.clone()
    } else {
        format!("[{}] {}", err.code.trim(), err.message)
    };
    let tried_summary = err
        .details
        .as_ref()
        .and_then(|d| d.get("tried"))
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let outcome = item.get("outcome")?.as_str()?.trim();
                    if outcome.is_empty() {
                        return None;
                    }
                    let label = item
                        .get("label")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("default");
                    Some(format!("{label}={outcome}"))
                })
                .collect::<Vec<_>>()
        })
        .filter(|list| !list.is_empty())
        .map(|list| format!(" (tried: {})", list.join(", ")))
        .unwrap_or_default();
    redact_string(&format!("{base}{tried_summary}"))
}

#[cfg(test)]
mod tests {
    use super::format_zhuye_error_event;
    use serde_json::json;
    use zhuye_protocol::ErrorEvent;

    #[test]
    fn format_error_event_preserves_code_and_tried_outcomes() {
        let ev = ErrorEvent {
            code: "ALL_CREDENTIALS_EXHAUSTED".to_string(),
            message: "all credentials exhausted (1 tried)".to_string(),
            details: Some(json!({
                "tried": [
                    { "label": "default", "outcome": "auth" }
                ],
                "attempts": 1
            })),
        };
        assert_eq!(
            format_zhuye_error_event(&ev),
            "[ALL_CREDENTIALS_EXHAUSTED] all credentials exhausted (1 tried) (tried: default=auth)"
        );
    }

    #[test]
    fn format_error_event_without_details_keeps_message() {
        let ev = ErrorEvent {
            code: "".to_string(),
            message: "plain boom".to_string(),
            details: None,
        };
        assert_eq!(format_zhuye_error_event(&ev), "plain boom");
    }
}
