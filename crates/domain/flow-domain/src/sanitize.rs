//! 基于 `zhuye-sanitize` 的脱敏封装，统一处理日志与 JSON 产物输出中的密钥泄露风险。

/// 判断字段键名是否属于潜在敏感凭据（用于 JSON 结构化脱敏与头部/环境变量掩码）。
pub fn is_sensitive_field_name(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase().replace('-', "_");
    upper.ends_with("_API_KEY")
        || upper.ends_with("_APIKEY")
        || upper.ends_with("_ACCESS_KEY")
        || upper.ends_with("_SECRET_KEY")
        || upper.ends_with("_TOKEN")
        || upper.ends_with("_SECRET")
        || upper.ends_with("_PASSWORD")
        || upper.ends_with("_PASSWD")
        || upper.ends_with("_PWD")
        || upper.ends_with("_PASSPHRASE")
        || upper.ends_with("_PRIVATE_KEY")
        || upper.ends_with("_CREDENTIAL")
        || upper.ends_with("_CREDENTIALS")
        || upper.ends_with("_COOKIE")
        || matches!(
            upper.as_str(),
            "API_KEY"
                | "APIKEY"
                | "ACCESS_KEY"
                | "SECRET"
                | "TOKEN"
                | "AUTH_TOKEN"
                | "AUTHORIZATION"
                | "PROXY_AUTHORIZATION"
                | "X_API_KEY"
                | "X_ZHUYE_FLOW_SECRET"
                | "BEARER_TOKEN"
                | "AWS_SESSION_TOKEN"
                | "PASSWORD"
                | "PASSWD"
                | "PWD"
                | "PASSPHRASE"
                | "PRIVATE_KEY"
                | "CREDENTIAL"
                | "CREDENTIALS"
                | "COOKIE"
                | "SET_COOKIE"
        )
}

/// 对输出文本执行密钥脱敏（叠加 `Basic `、GitLab `glpat-` 与 Google `AIza` 令牌兜底）。
pub fn redact_secrets(input: &str) -> String {
    let mut out = zhuye_sanitize::redact_string(input);
    // 补充 `Basic <base64>` 鉴权头与常见云/Git 令牌模式脱敏。
    if out.contains("Basic ") || out.contains("basic ") {
        out = redact_prefix_token(&out, "Basic ", "Basic [REDACTED]");
        out = redact_prefix_token(&out, "basic ", "Basic [REDACTED]");
    }
    if out.contains("glpat-") {
        out = redact_prefix_token(&out, "glpat-", "[REDACTED:gitlab_token]");
    }
    if out.contains("AIza") {
        out = redact_prefix_token(&out, "AIza", "[REDACTED:google_api_key]");
    }
    if out.contains("zf_pat_") {
        out = redact_prefix_token(&out, "zf_pat_", "[REDACTED:zf_pat]");
    }
    out
}

/// 先按注入的真实密钥值执行精准脱敏（按长度降序避免前缀截断残留），再执行通用正则/前缀兜底。
pub fn redact_with_values(input: &str, secret_values: &[&str]) -> String {
    let mut out = input.to_string();
    let mut vals: Vec<&str> = secret_values
        .iter()
        .copied()
        .map(str::trim)
        .filter(|s| s.len() >= 4)
        .collect();
    vals.sort_by_key(|s| std::cmp::Reverse(s.len()));
    vals.dedup();
    for secret in vals {
        if out.contains(secret) {
            out = out.replace(secret, "[REDACTED:secret]");
        }
    }
    redact_secrets(&out)
}

fn redact_prefix_token(input: &str, prefix: &str, replacement: &str) -> String {
    let min_len = if prefix.eq_ignore_ascii_case("Basic ") {
        4
    } else {
        8
    };
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(prefix) {
        result.push_str(&rest[..idx]);
        let after = &rest[idx + prefix.len()..];
        let token_len = after
            .bytes()
            .take_while(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
            })
            .count();
        if token_len >= min_len {
            result.push_str(replacement);
            rest = &after[token_len..];
        } else {
            result.push_str(prefix);
            rest = after;
        }
    }
    result.push_str(rest);
    result
}

/// 递归对 JSON 值中的字符串执行密钥脱敏（对敏感键名的非空标量与非空数组强制整值脱敏）。
pub fn redact_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(redact_secrets(s)),
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(redact_json_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let next = if is_sensitive_field_name(k) {
                    match v {
                        serde_json::Value::String(s) if !s.trim().is_empty() => {
                            serde_json::Value::String("[REDACTED]".to_string())
                        }
                        serde_json::Value::Number(_) => {
                            serde_json::Value::String("[REDACTED]".to_string())
                        }
                        serde_json::Value::Array(arr) if !arr.is_empty() => {
                            serde_json::Value::Array(
                                arr.iter()
                                    .map(|_| serde_json::Value::String("[REDACTED]".to_string()))
                                    .collect(),
                            )
                        }
                        other => redact_json_value(other),
                    }
                } else {
                    redact_json_value(v)
                };
                out.insert(k.clone(), next);
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

/// 在通用密钥脱敏之外，对凭据声明的自定义 `sensitive_output_fields` 字段名强制整值掩码。
pub fn redact_named_fields(
    value: &serde_json::Value,
    extra_fields: &[String],
) -> serde_json::Value {
    let mut out = redact_json_value(value);
    if extra_fields.is_empty() {
        return out;
    }
    let lowered: std::collections::BTreeSet<String> = extra_fields
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !lowered.is_empty() {
        mask_extra_keys(&mut out, &lowered);
    }
    out
}

fn mask_extra_keys(value: &mut serde_json::Value, keys: &std::collections::BTreeSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if keys.contains(&k.to_ascii_lowercase()) && !v.is_null() {
                    *v = serde_json::Value::String("[REDACTED]".to_string());
                } else {
                    mask_extra_keys(v, keys);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                mask_extra_keys(item, keys);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_structured_sensitive_json_keys_and_tokens() {
        let v = serde_json::json!({
            "password": "short",
            "api_key": "raw-custom-key",
            "Authorization": "Basic dXNlcjpwYXNzMTIzNDU=",
            "nested": { "token": "abc12345", "ok": "hello" }
        });
        let redacted = redact_json_value(&v);
        assert_eq!(redacted["password"], "[REDACTED]");
        assert_eq!(redacted["api_key"], "[REDACTED]");
        assert_eq!(redacted["Authorization"], "[REDACTED]");
        assert_eq!(redacted["nested"]["token"], "[REDACTED]");
        assert_eq!(redacted["nested"]["ok"], "hello");

        assert!(redact_secrets("header Basic dXNlcjpwYXNzMTIzNDU=").contains("[REDACTED]"));
        assert!(redact_secrets("token zf_pat_1234567890abcdef").contains("[REDACTED:zf_pat]"));
    }

    #[test]
    fn redacts_custom_named_fields() {
        let v = serde_json::json!({
            "public_field": "ok",
            "Customer_Secret": "top-secret",
            "nested": [{ "internal_id": "u-123" }]
        });
        let redacted = redact_named_fields(&v, &["customer_secret".into(), "internal_id".into()]);
        assert_eq!(redacted["public_field"], "ok");
        assert_eq!(redacted["Customer_Secret"], "[REDACTED]");
        assert_eq!(redacted["nested"][0]["internal_id"], "[REDACTED]");
    }
}
