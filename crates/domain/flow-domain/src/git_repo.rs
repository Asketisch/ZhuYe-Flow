//! Git 代码仓库地址、分支名、工作区相对路径校验与工作分支命名规则（纯领域层）。

use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

/// 校验并规范化远端 Git 仓库 URL（默认拒绝本地路径与 `file://`，仅显式调用 `validate_repo_url_with_policy(..., true)` 才放行）。
pub fn validate_repo_url(raw: &str) -> Result<String, String> {
    validate_repo_url_with_policy(raw, false)
}

/// 按策略校验 Git 仓库 URL（`allow_local = false` 时禁止 `file://` 与宿主机绝对路径，并拦截 SSH 选项注入主机名）。
pub fn validate_repo_url_with_policy(raw: &str, allow_local: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("仓库地址不能为空".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("仓库地址不能以 `-` 开头（防止 Git 参数注入）".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("仓库地址不能包含空白或控制字符".to_string());
    }
    for bad in ['`', '$', ';', '|', '&', '>', '<', '"', '\''] {
        if trimmed.contains(bad) {
            return Err(format!("仓库地址包含非法字符 `{bad}`"));
        }
    }

    if let Some(rest) = trimmed.strip_prefix("ssh://") {
        let authority = rest.split('/').next().unwrap_or_default();
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        if host_port.is_empty() || host_port.starts_with('-') {
            return Err("SSH 仓库主机名非法（禁止以 `-` 开头防选项注入）".to_string());
        }
        return Ok(trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("git@") {
        let Some((host, repo)) = rest.split_once(':') else {
            return Err("SCP 风格 Git 仓库地址缺少 `:` 路径分隔符".to_string());
        };
        if host.is_empty() || host.starts_with('-') || repo.is_empty() {
            return Err("SSH 仓库主机名或路径非法".to_string());
        }
        return Ok(trimmed.to_string());
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return Ok(trimmed.to_string());
    }
    if trimmed.starts_with("file://") || trimmed.starts_with('/') {
        if !allow_local {
            return Err("非平台管理员禁止注册宿主机本地路径或 file:// 仓库".to_string());
        }
        return Ok(trimmed.to_string());
    }

    Err(
        "不支持的仓库地址格式（仅支持 https://、http://、ssh://、git@host:repo 或授权的本地路径）"
            .to_string(),
    )
}

/// 从仓库 URL 推断默认名称（去除 `.git` 后缀与路径前缀）。
pub fn derive_repo_name(repo_url: &str) -> String {
    let trimmed = repo_url.trim().trim_end_matches('/');
    let seg = trimmed
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repository")
        .trim_end_matches(".git");
    let sanitized: String = seg
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "repository".to_string()
    } else {
        sanitized
    }
}

/// 校验 Git 分支名称是否合法且无注入风险。
pub fn validate_branch_name(raw: &str) -> Result<String, String> {
    let branch = raw.trim();
    if branch.is_empty() {
        return Err("分支名称不能为空".to_string());
    }
    if branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with('.')
        || branch.ends_with(".lock")
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
    {
        return Err(format!("非法 Git 分支名称 `{branch}`"));
    }
    if branch.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '~' | '^'
                    | ':'
                    | '?'
                    | '*'
                    | '['
                    | '\\'
                    | '`'
                    | '$'
                    | ';'
                    | '|'
                    | '&'
                    | '>'
                    | '<'
                    | '"'
                    | '\''
            )
    }) {
        return Err(format!("Git 分支名称 `{branch}` 含有非法字符"));
    }
    Ok(branch.to_string())
}

/// 校验并规范化工作分支前缀（为空则回退 `flow/`）。
pub fn normalize_work_branch_prefix(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok("flow/".to_string());
    }
    let check = t.trim_end_matches('/');
    validate_branch_name(check)?;
    Ok(if t.ends_with('/') {
        t.to_string()
    } else {
        format!("{t}/")
    })
}

/// 为指定 Run 生成确定性隔离工作分支名。
pub fn generate_work_branch(prefix: &str, run_id: Uuid) -> String {
    let pfx = normalize_work_branch_prefix(prefix).unwrap_or_else(|_| "flow/".to_string());
    let short = &run_id.simple().to_string()[..8];
    format!("{pfx}run-{short}")
}

/// 安全校验工作区内相对路径（拦截绝对路径、父目录穿越、空字节与 `.git` 控制目录）。
pub fn validate_workspace_rel_path(rel: &str, allow_hidden: bool) -> Result<PathBuf, String> {
    let cleaned = rel.trim().replace('\\', "/");
    if cleaned.is_empty() || cleaned.contains('\0') {
        return Err("路径不能为空或包含空字节".to_string());
    }
    let path = Path::new(&cleaned);
    if path.is_absolute() {
        return Err("不允许访问工作区外绝对路径".to_string());
    }
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.eq_ignore_ascii_case(".git") || s.eq_ignore_ascii_case(".zhuye_flow_scratch") {
                    return Err(format!("禁止访问内部控制目录 `{s}`"));
                }
                if !allow_hidden && s.starts_with('.') {
                    return Err(format!("禁止修改隐藏文件 `{s}`"));
                }
                normalized.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("路径越权或存在目录穿越: `{rel}`"));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err("目标相对路径不能为空".to_string());
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_and_branch_validation_blocks_injection() {
        assert!(validate_repo_url("https://github.com/org/repo.git").is_ok());
        assert!(validate_repo_url("git@github.com:org/repo.git").is_ok());
        assert!(validate_repo_url("--upload-pack=evil").is_err());
        assert!(validate_repo_url("https://a.com/repo.git;rm -rf /").is_err());

        assert_eq!(
            derive_repo_name("https://github.com/org/demo.git"),
            "demo".to_string()
        );
        assert!(validate_branch_name("feat/login-fix").is_ok());
        assert!(validate_branch_name("../HEAD").is_err());
        assert!(validate_branch_name("main;whoami").is_err());
        assert!(validate_workspace_rel_path("src/main.rs", false).is_ok());
        assert!(validate_workspace_rel_path("../secret", false).is_err());
        assert!(validate_workspace_rel_path(".git/config", true).is_err());
    }
}
