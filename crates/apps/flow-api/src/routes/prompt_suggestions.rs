#![deny(warnings)]
//! 对话工作台下一步输入预测（Suggested Next Prompt）：
//! 仅针对用户主动发起且已完成的回合产出短建议，经整词脱敏与文字体系一致性门禁过滤。

use axum::Json;
use axum::extract::{Path, State};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;

/// 建议文本长度上限（字符）。
pub const MAX_SUGGESTION_CHARS: usize = 500;

/// 检查环境开关是否启用输入预测（默认开启，可通过 `ZHUYE_FLOW_PROMPT_SUGGESTIONS=0` 关闭）。
pub fn is_enabled() -> bool {
    !matches!(
        std::env::var("ZHUYE_FLOW_PROMPT_SUGGESTIONS")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("0" | "false" | "FALSE" | "off" | "OFF")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ScriptFamily {
    Cjk,
    Cyrillic,
    Arabic,
    Hangul,
    OtherNonLatin,
}

fn classify_char_script(c: char) -> Option<ScriptFamily> {
    if !c.is_alphabetic() || c.is_ascii_alphabetic() {
        return None;
    }
    let cp = c as u32;
    if (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
    {
        Some(ScriptFamily::Cjk)
    } else if (0xAC00..=0xD7AF).contains(&cp) {
        Some(ScriptFamily::Hangul)
    } else if (0x0400..=0x04FF).contains(&cp) {
        Some(ScriptFamily::Cyrillic)
    } else if (0x0600..=0x06FF).contains(&cp) {
        Some(ScriptFamily::Arabic)
    } else if cp > 0x024F {
        Some(ScriptFamily::OtherNonLatin)
    } else {
        None
    }
}

/// 过滤并校验候选下一步提示：
/// 1. 经 `redact_display_whole_token` 整词脱敏；
/// 2. 丢弃空文本、无字母数字或超长建议；
/// 3. 拦截近期用户消息未出现过的文字体系（Latin 始终放行，Han/Hiragana/Katakana 归为 CJK）。
pub fn sanitize_and_validate_suggestion(
    candidate: &str,
    recent_user_messages: &[String],
    known_secrets: &[&str],
) -> Option<String> {
    let masked =
        flow_domain::sanitize_display::redact_display_whole_token(candidate, known_secrets);
    let trimmed = masked.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_SUGGESTION_CHARS
        || !trimmed.chars().any(char::is_alphanumeric)
    {
        return None;
    }
    let user_has_letters = recent_user_messages
        .iter()
        .any(|m| m.chars().any(char::is_alphabetic));
    if user_has_letters {
        let mut allowed_scripts = std::collections::BTreeSet::new();
        for msg in recent_user_messages.iter().rev().take(5) {
            for c in msg.chars() {
                if let Some(fam) = classify_char_script(c) {
                    allowed_scripts.insert(fam);
                }
            }
        }
        for c in trimmed.chars() {
            if let Some(fam) = classify_char_script(c)
                && !allowed_scripts.contains(&fam)
            {
                return None;
            }
        }
    }
    Some(trimmed.to_string())
}

fn derive_followup_hint(last_user: &str, last_assistant: &str) -> Option<&'static str> {
    let combined = format!("{last_user}\n{last_assistant}").to_ascii_lowercase();
    let is_zh = last_user
        .chars()
        .any(|c| classify_char_script(c) == Some(ScriptFamily::Cjk));
    if combined.contains("error")
        || combined.contains("fail")
        || combined.contains("失败")
        || combined.contains("报错")
    {
        return Some(if is_zh {
            "帮我定位根因并给出最小修复方案"
        } else {
            "Find the root cause and propose a minimal fix"
        });
    }
    if combined.contains("plan") || combined.contains("方案") || combined.contains("规划") {
        return Some(if is_zh {
            "按上述方案拆解可执行的验证步骤"
        } else {
            "Break this plan into verifiable implementation steps"
        });
    }
    if combined.contains("test") || combined.contains("测试") {
        return Some(if is_zh {
            "运行相关测试并总结失败项与覆盖缺口"
        } else {
            "Run the relevant tests and summarize failures or gaps"
        });
    }
    if is_zh {
        Some("总结下一步最值得优先处理的事项")
    } else {
        Some("Summarize the highest-priority next step")
    }
}

/// 获取指定对话会话的下一步建议输入（只读、离线安全、无额外付费 LLM 消耗）。
pub async fn get_suggested_prompt(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    if !is_enabled() {
        return Ok(Json(json!({ "enabled": false, "suggestion": null })));
    }
    let _session = state
        .storage
        .assistant()
        .get_session(session_id, auth.user_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("对话会话不存在或无权访问".to_string()))?;
    let messages = state.storage.assistant().list_messages(session_id).await?;
    let user_msgs: Vec<String> = messages
        .iter()
        .filter(|m| m.role == "user")
        .map(|m| m.content.clone())
        .collect();
    let last_user = match user_msgs.last() {
        Some(u) => u.as_str(),
        None => return Ok(Json(json!({ "enabled": true, "suggestion": null }))),
    };
    let last_assistant = messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .map_or("", |m| m.content.as_str());
    let raw = derive_followup_hint(last_user, last_assistant).unwrap_or("");
    let suggestion = sanitize_and_validate_suggestion(raw, &user_msgs, &[]);
    Ok(Json(json!({ "enabled": true, "suggestion": suggestion })))
}

/// 挂载输入预测路由到 `/api/v1`。
pub fn mount_routes(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router.route(
        "/assistant/sessions/{id}/suggested-prompt",
        axum::routing::get(get_suggested_prompt),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_cross_script_drift_and_masks_whole_tokens() {
        let zh_history = vec!["帮我检查构建状态".to_string()];
        assert!(sanitize_and_validate_suggestion("Проверьте статус", &zh_history, &[]).is_none());
        assert_eq!(
            sanitize_and_validate_suggestion("继续检查 CLI 日志", &zh_history, &[]),
            Some("继续检查 CLI 日志".to_string())
        );
        let masked = sanitize_and_validate_suggestion(
            "使用 alpha 重试 alpha.example.com",
            &["请帮我处理 alpha".to_string()],
            &["alpha"],
        )
        .unwrap();
        assert!(masked.contains("[REDACTED:secret]"));
        assert!(masked.contains("alpha.example.com"));
        assert!(sanitize_and_validate_suggestion("...", &zh_history, &[]).is_none());
    }
}
