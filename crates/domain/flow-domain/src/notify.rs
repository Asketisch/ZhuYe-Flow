//! 通知机器人通道载荷格式化与模板渲染（企微 / 飞书 / 钉钉 / Webhook）。

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// 模板渲染变量上下文。
#[derive(Debug, Clone, Default)]
pub struct NotifyTemplateVars {
    pub event: String,
    pub project: String,
    pub workflow: String,
    pub run_id: String,
    pub status: String,
    pub summary: String,
    pub url: String,
}

use std::collections::BTreeMap;

/// 默认通知消息模板。
const DEFAULT_NOTIFY_TEMPLATE: &str = "**[ZhuYe-Flow {{event}}]** 项目 `{{project}}` · 工作流 `{{workflow}}`\n> 状态: `{{status}}` · Run: `{{run_id}}`\n\n{{summary}}";

fn notify_vars_map(vars: &NotifyTemplateVars) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("event".to_string(), json!(vars.event)),
        ("project".to_string(), json!(vars.project)),
        ("workflow".to_string(), json!(vars.workflow)),
        ("run_id".to_string(), json!(vars.run_id)),
        ("status".to_string(), json!(vars.status)),
        ("summary".to_string(), json!(vars.summary)),
        ("url".to_string(), json!(vars.url)),
    ])
}

/// 严格模式渲染机器人通知模板，引用未定义占位符或语法错误时返回错误。
pub fn render_notification_text_strict(
    template: &str,
    vars: &NotifyTemplateVars,
) -> Result<String, crate::TemplateError> {
    let tpl = if template.trim().is_empty() {
        DEFAULT_NOTIFY_TEMPLATE
    } else {
        template
    };
    let ctx = notify_vars_map(vars);
    crate::render_str_strict(tpl, &ctx)
}

/// 渲染机器人消息文案（基于严格 `minijinja`；自定义模板报错时显式回退默认模板并附告警，不静默透传未渲染占位符）。
pub fn render_notification_text(template: &str, vars: &NotifyTemplateVars) -> String {
    match render_notification_text_strict(template, vars) {
        Ok(rendered) => rendered,
        Err(err) => {
            let fallback = render_notification_text_strict("", vars)
                .unwrap_or_else(|_| format!("[ZhuYe-Flow {}] {}", vars.event, vars.summary));
            format!(
                "{fallback}\n\n> [模板渲染警告] 自定义通知模板存在未定义变量或语法错误，已回退默认模板：{err}"
            )
        }
    }
}

/// 按通道格式生成企微 / 飞书 / 钉钉 / 通用 Webhook 请求体。
pub fn build_channel_payload(
    channel: &str,
    title: &str,
    markdown_body: &str,
    meta: Value,
) -> Value {
    match channel {
        "wecom" => json!({
            "msgtype": "markdown",
            "markdown": { "content": markdown_body },
        }),
        "feishu" => json!({
            "msg_type": "interactive",
            "card": {
                "header": {
                    "title": { "tag": "plain_text", "content": title },
                    "template": "indigo"
                },
                "elements": [
                    { "tag": "markdown", "content": markdown_body }
                ]
            }
        }),
        "dingtalk" => json!({
            "msgtype": "markdown",
            "markdown": {
                "title": title,
                "text": markdown_body,
            }
        }),
        _ => json!({
            "title": title,
            "markdown": markdown_body,
            "meta": meta,
        }),
    }
}

/// 标准 RFC 2104 HMAC-SHA256 十六进制签名，供 Webhook 验签使用。
pub fn hmac_sha256_hex(secret: &[u8], payload: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut key_block = [0u8; BLOCK];
    if secret.len() > BLOCK {
        let hashed = Sha256::digest(secret);
        key_block[..hashed.len()].copy_from_slice(&hashed);
    } else {
        key_block[..secret.len()].copy_from_slice(secret);
    }

    let mut o_pad = [0x5c_u8; BLOCK];
    let mut i_pad = [0x36_u8; BLOCK];
    for i in 0..BLOCK {
        o_pad[i] ^= key_block[i];
        i_pad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(i_pad);
    inner.update(payload);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_pad);
    outer.update(inner_hash);
    let digest = outer.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_channels_and_hmac() {
        let txt = render_notification_text(
            "",
            &NotifyTemplateVars {
                event: "run.failed".to_string(),
                project: "core".to_string(),
                workflow: "ci".to_string(),
                run_id: "r1".to_string(),
                status: "failed".to_string(),
                summary: "build broke".to_string(),
                url: "http://localhost:8090".to_string(),
            },
        );
        assert!(txt.contains("build broke"));
        let feishu = build_channel_payload("feishu", "提醒", &txt, json!({}));
        assert_eq!(feishu["msg_type"], "interactive");
        let sig = hmac_sha256_hex(b"key", b"The quick brown fox jumps over the lazy dog");
        assert_eq!(
            sig,
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        let vars = NotifyTemplateVars {
            event: "run.failed".to_string(),
            summary: "boom".to_string(),
            ..Default::default()
        };
        assert!(render_notification_text_strict("{{ missing_var }}", &vars).is_err());
        let safe = render_notification_text("{{ missing_var }}", &vars);
        assert!(!safe.contains("{{ missing_var }}"));
        assert!(safe.contains("模板渲染警告"));
    }
}
