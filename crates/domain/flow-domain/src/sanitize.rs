//! 基于 `zhuye-sanitize` 的脱敏封装，统一处理日志与 JSON 产物输出中的密钥泄露风险。

/// 对输出文本执行密钥脱敏。
pub fn redact_secrets(input: &str) -> String {
    zhuye_sanitize::redact_string(input)
}

/// 递归对 JSON 值中的字符串执行密钥脱敏。
pub fn redact_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(redact_secrets(s)),
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(redact_json_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), redact_json_value(v));
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}
