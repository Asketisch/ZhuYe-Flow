//! 面向展示与发布的精细化脱敏及明文密钥泄漏扫描。
//!
//! - 日志与诊断路径继续使用 `sanitize::redact_secrets` / `redact_with_values`（严格子串脱敏）；
//! - 面向人类阅读的回复/思考正文使用 `redact_display_whole_token`（整词边界脱敏，防止误伤域名/邮箱）；
//! - `.ifpkg` 工作流包导出与资产发布前使用 `find_secret_leaks_in_ir`（发现即阻断，绝不静默脱敏）。

use flow_protocol::WorkflowIr;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 盲替换允许的最短已存密钥长度（短于 4 字符极易误伤普通数字与单词）。
pub const MIN_SHORT_SECRET_LENGTH: usize = 4;

/// 纯数字短口令（4..=7 位）仅在以下标签邻近时触发脱敏。
const NUMBER_LABELS: &[&str] = &[
    "pin",
    "pass",
    "password",
    "passwd",
    "pwd",
    "code",
    "otp",
    "token",
    "secret",
    "密码",
    "口令",
    "验证码",
];

/// 发布/导出前扫描命中的单条疑似密钥泄漏项（不包含密钥明文）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretLeakHit {
    pub field_path: String,
    pub rule: String,
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_domain_like_context(bytes: &[u8], start: usize, end: usize) -> bool {
    let prev = start.checked_sub(1).and_then(|i| bytes.get(i).copied());
    let next = bytes.get(end).copied();
    matches!(prev, Some(b'@' | b'.')) || matches!(next, Some(b'.' | b'@'))
}

fn has_nearby_number_label(input: &str, byte_start: usize) -> bool {
    let mut window_start = byte_start.saturating_sub(24);
    while window_start > 0 && !input.is_char_boundary(window_start) {
        window_start -= 1;
    }
    let prefix = input[window_start..byte_start].to_ascii_lowercase();
    NUMBER_LABELS.iter().any(|lbl| prefix.contains(lbl))
}

/// 在人类可读正文中按**整词边界**掩码已知密钥值（避免破坏单词、邮箱或域名内部子串）。
///
/// 防御依据：
/// 1. 长度小于 4 的已存值直接忽略，避免隐藏普通年份/编号；
/// 2. 4..=7 位纯数字仅在 `pin`/`password`/`密码`/`验证码` 等标签邻近时脱敏；
/// 3. 仍叠加常见密钥前缀（`sk-` / `ghp_` / `zf_pat_` / `glpat-` / `AIza` / `Basic `）识别。
pub fn redact_display_whole_token(input: &str, secret_values: &[&str]) -> String {
    let mut vals: Vec<&str> = secret_values
        .iter()
        .copied()
        .map(str::trim)
        .filter(|s| s.len() >= MIN_SHORT_SECRET_LENGTH)
        .collect();
    vals.sort_by_key(|s| std::cmp::Reverse(s.len()));
    vals.dedup();

    let mut out = input.to_string();
    for secret in vals {
        let is_short_digits = secret.len() <= 7 && secret.bytes().all(|b| b.is_ascii_digit());
        out = replace_whole_token(&out, secret, "[REDACTED:secret]", is_short_digits);
    }
    crate::sanitize::redact_secrets(&out)
}

fn replace_whole_token(
    input: &str,
    needle: &str,
    replacement: &str,
    require_number_label: bool,
) -> String {
    if !input.contains(needle) {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = input[cursor..].find(needle) {
        let start = cursor + rel;
        let end = start + needle.len();
        let left_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_word_byte(bytes[end]);
        let domain_safe = !is_domain_like_context(bytes, start, end);
        let label_ok = !require_number_label || has_nearby_number_label(input, start);
        if left_ok && right_ok && domain_safe && label_ok {
            result.push_str(&input[cursor..start]);
            result.push_str(replacement);
            cursor = end;
        } else {
            result.push_str(&input[cursor..end]);
            cursor = end;
        }
    }
    result.push_str(&input[cursor..]);
    result
}

/// 扫描单段文本中的已知密钥明文与常见令牌格式（只返回命中规则名，绝不回显明文）。
pub fn find_secret_leaks_in_text(
    field_path: &str,
    text: &str,
    known_secrets: &[&str],
) -> Vec<SecretLeakHit> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (prefix, rule) in [
        ("sk-", "api_key_prefix_sk"),
        ("ghp_", "github_pat"),
        ("github_pat_", "github_fine_grained_pat"),
        ("glpat-", "gitlab_pat"),
        ("AIza", "google_api_key"),
        ("AKIA", "aws_access_key"),
        ("zf_pat_", "zhuye_flow_pat"),
        ("xoxb-", "slack_bot_token"),
        ("xoxp-", "slack_user_token"),
        ("-----BEGIN PRIVATE KEY-----", "pem_private_key"),
        ("-----BEGIN RSA PRIVATE KEY-----", "pem_rsa_private_key"),
        ("-----BEGIN OPENSSH PRIVATE KEY-----", "openssh_private_key"),
    ] {
        if has_realistic_secret_prefix(text, prefix) {
            hits.push(SecretLeakHit {
                field_path: field_path.to_string(),
                rule: rule.to_string(),
            });
        }
    }
    if text.contains("Basic ") {
        let redacted = crate::sanitize::redact_secrets(text);
        if redacted != text {
            hits.push(SecretLeakHit {
                field_path: field_path.to_string(),
                rule: "basic_auth_header".to_string(),
            });
        }
    }
    for secret in known_secrets {
        let trimmed = secret.trim();
        if trimmed.len() >= MIN_SHORT_SECRET_LENGTH && text.contains(trimmed) {
            hits.push(SecretLeakHit {
                field_path: field_path.to_string(),
                rule: "known_credential_value".to_string(),
            });
            break;
        }
    }
    hits
}

fn has_realistic_secret_prefix(text: &str, prefix: &str) -> bool {
    if prefix.starts_with("-----BEGIN") {
        return text.contains(prefix);
    }
    let mut rest = text;
    while let Some(idx) = rest.find(prefix) {
        let after = &rest[idx + prefix.len()..];
        let token_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count();
        if token_len >= 10 {
            return true;
        }
        rest = after;
    }
    false
}

/// 递归扫描工作流 IR 中的全部文本字段，导出或发布前拦截疑似明文密钥。
pub fn find_secret_leaks_in_ir(ir: &WorkflowIr, known_secrets: &[&str]) -> Vec<SecretLeakHit> {
    let mut hits = Vec::new();
    hits.extend(find_secret_leaks_in_text(
        "description",
        &ir.description,
        known_secrets,
    ));
    for (k, v) in &ir.sandbox.env.plain {
        hits.extend(find_secret_leaks_in_text(
            &format!("sandbox.env.plain.{k}"),
            v,
            known_secrets,
        ));
    }
    if let Some(mgr) = &ir.manager
        && let Some(p) = &mgr.prompt
    {
        hits.extend(find_secret_leaks_in_text(
            "manager.prompt",
            p,
            known_secrets,
        ));
    }
    for node in ir.nodes.iter().chain(ir.finally_nodes.iter()) {
        let base = format!("nodes.{}", node.id);
        hits.extend(find_secret_leaks_in_text(
            &format!("{base}.title"),
            &node.title,
            known_secrets,
        ));
        if let Some(cond) = &node.skip_condition {
            hits.extend(find_secret_leaks_in_text(
                &format!("{base}.skip_condition"),
                cond,
                known_secrets,
            ));
        }
        match &node.kind {
            flow_protocol::NodeKind::Agent {
                node_prompt: Some(p),
                ..
            } => hits.extend(find_secret_leaks_in_text(
                &format!("{base}.node_prompt"),
                p,
                known_secrets,
            )),
            flow_protocol::NodeKind::Approval { prompt, .. } => hits.extend(
                find_secret_leaks_in_text(&format!("{base}.prompt"), prompt, known_secrets),
            ),
            _ => {}
        }
        for (k, v) in &node.config {
            walk_json_leaks(&format!("{base}.config.{k}"), v, known_secrets, &mut hits);
        }
        for (k, v) in &node.inject_variables {
            walk_json_leaks(
                &format!("{base}.inject_variables.{k}"),
                v,
                known_secrets,
                &mut hits,
            );
        }
        if let Some(patch) = &node.sandbox {
            for (k, v) in &patch.env.plain {
                hits.extend(find_secret_leaks_in_text(
                    &format!("{base}.sandbox.env.plain.{k}"),
                    v,
                    known_secrets,
                ));
            }
        }
    }
    hits
}

fn walk_json_leaks(path: &str, val: &Value, known_secrets: &[&str], hits: &mut Vec<SecretLeakHit>) {
    match val {
        Value::String(s) => hits.extend(find_secret_leaks_in_text(path, s, known_secrets)),
        Value::Array(arr) => {
            for (i, item) in arr.iter().enumerate() {
                walk_json_leaks(&format!("{path}[{i}]"), item, known_secrets, hits);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                walk_json_leaks(&format!("{path}.{k}"), v, known_secrets, hits);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_token_masking_preserves_words_and_domains() {
        let masked = redact_display_whole_token(
            "Visit alpha.example.com and contact user@alpha.org, key is alpha and pin 1234",
            &["alpha", "1234", "ab"],
        );
        assert!(masked.contains("alpha.example.com"));
        assert!(masked.contains("user@alpha.org"));
        assert!(masked.contains("key is [REDACTED:secret]"));
        assert!(masked.contains("pin [REDACTED:secret]"));
        assert!(masked.contains("ab") || !masked.contains("[REDACTED:secret] [REDACTED:secret]"));

        let unlabeled = redact_display_whole_token("Order year 2026 count 1234", &["1234"]);
        assert!(unlabeled.contains("1234"));
    }

    #[test]
    fn secret_leak_scanner_reports_field_paths_without_values() {
        let secret = "sk-proj1234567890abcdef";
        let hits =
            find_secret_leaks_in_text("nodes.build.config.prompt", &format!("token={secret}"), &[]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].field_path, "nodes.build.config.prompt");
        assert_eq!(hits[0].rule, "api_key_prefix_sk");

        let clean = find_secret_leaks_in_text("nodes.build.title", "task-list-view", &[]);
        assert!(clean.is_empty());
    }
}
