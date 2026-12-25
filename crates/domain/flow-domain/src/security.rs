//! 通用安全基元：口令强度策略、常量时间字节比较、默认/占位密钥检测与 PAT Scope 校验。

/// 全平台统一最小口令长度。
pub const MIN_PASSWORD_LEN: usize = 8;

/// 全平台统一最大口令长度（防止超长输入造成 Argon2 CPU DoS）。
pub const MAX_PASSWORD_LEN: usize = 256;

/// 校验口令强度（统一注册与重置入口）。
pub fn validate_password_strength(password: &str) -> Result<(), String> {
    let char_len = password.chars().count();
    if password.trim().is_empty() || char_len < MIN_PASSWORD_LEN {
        return Err(format!("密码长度至少 {MIN_PASSWORD_LEN} 位且不能为纯空白"));
    }
    if char_len > MAX_PASSWORD_LEN {
        return Err(format!("密码长度不能超过 {MAX_PASSWORD_LEN} 位"));
    }
    Ok(())
}

/// 常量时间字节序列比较（用于 Webhook 密钥哈希与签名校验，防时序侧信道）。
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// 检查密钥是否为空、过短或属于已知开发默认/占位字符串（生产启动 fail-closed）。
pub fn is_weak_or_placeholder_secret(val: &str) -> bool {
    let trimmed = val.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.len() < 16 {
        return true;
    }
    matches!(
        lower.as_str(),
        "zhuye-flow-dev-jwt-secret-change-me"
            | "zhuye-flow-dev-master-key-change-me"
            | "dev-jwt-secret"
            | "dev-master-key"
            | "replace_with_32_byte_hex_or_base64_master_key"
            | "replace_with_random_jwt_signing_secret"
            | "change_me_postgres_password"
            | "zhuye_flow_dev"
            | "changeme"
    ) || lower.contains("change-me")
        || lower.contains("change_me")
        || lower.starts_with("replace_with_")
}

/// 判定 PAT 的 `scopes` 列表是否允许执行目标权限动作。
///
/// 约定：
/// - `scopes` 为 `None` 表示会话 JWT（拥有用户完整权限）；
/// - `scopes` 含 `"*"` 或 `"admin"` 时允许全部动作；
/// - 细分 scope 遵循最小权限原则：`"runs:read"`/`"workflows:write"` 等窄权限不再隐式授予全项目 `"read"`；
/// - `"write"` 允许 `*:write` 与 `"read"`，`"read"` 允许 `*:read` 与 `"read"`。
pub fn pat_scope_allows(scopes: Option<&[String]>, required: &str) -> bool {
    let Some(list) = scopes else {
        return true;
    };
    if list.is_empty() {
        return false;
    }
    list.iter().any(|s| {
        let norm = s.trim().to_ascii_lowercase();
        norm == "*"
            || norm == "admin"
            || norm == required
            || (required == "read" && matches!(norm.as_str(), "read" | "write"))
            || (required.ends_with(":read") && matches!(norm.as_str(), "read" | "write"))
            || (required.ends_with(":write") && norm == "write")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_and_constant_time_and_weak_secret() {
        assert!(validate_password_strength("1234567").is_err());
        assert!(validate_password_strength("        ").is_err());
        assert!(validate_password_strength("12345678").is_ok());
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(is_weak_or_placeholder_secret("dev-jwt-secret"));
        assert!(is_weak_or_placeholder_secret(
            "zhuye-flow-dev-master-key-change-me"
        ));
        assert!(is_weak_or_placeholder_secret("short"));
        assert!(!is_weak_or_placeholder_secret(
            "9f4a8c12e7b53d06a1f2c8e4b7d93012"
        ));
    }

    #[test]
    fn pat_scopes_enforce_least_privilege() {
        assert!(pat_scope_allows(None, "admin"));
        let read_only = vec!["read".to_string()];
        assert!(pat_scope_allows(Some(&read_only), "read"));
        assert!(pat_scope_allows(Some(&read_only), "runs:read"));
        assert!(!pat_scope_allows(Some(&read_only), "runs:write"));
        assert!(!pat_scope_allows(Some(&read_only), "workflows:write"));
        let narrow = vec!["runs:read".to_string()];
        assert!(!pat_scope_allows(Some(&narrow), "read"));
        assert!(pat_scope_allows(Some(&narrow), "runs:read"));
        let empty: Vec<String> = vec![];
        assert!(!pat_scope_allows(Some(&empty), "read"));
    }
}
