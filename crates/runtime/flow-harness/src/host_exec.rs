//! 宿主无沙箱执行守卫、受控工作区文件解析与有界流式输出读取工具。

use std::path::{Component, Path, PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt};

/// 解析宿主无沙箱执行开关值（默认 fail-closed）。
fn env_allows_host_exec(raw: Option<&str>) -> bool {
    matches!(
        raw.map(str::trim),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

/// 检查是否显式开启了宿主侧无沙箱执行开发开关（默认 fail-closed）。
pub fn host_unsandboxed_exec_allowed() -> bool {
    let val = std::env::var("ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC").ok();
    env_allows_host_exec(val.as_deref())
}

/// 在无 Docker 容器时执行宿主命令前的统一守卫。
pub fn ensure_host_exec_allowed(kind: &str) -> Result<(), String> {
    if host_unsandboxed_exec_allowed() {
        Ok(())
    } else {
        Err(format!(
            "安全策略默认拒绝在 Worker 宿主机无沙箱执行 `{kind}`；请配置 Docker 沙箱容器，或仅在本地离线开发时显式设置 ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1"
        ))
    }
}

/// 将相对路径严格解析并限制在 `root` 目录内（拒绝绝对路径、`..` 与符号链接逃逸）。
pub fn resolve_contained_file(root: &Path, raw_rel: &str) -> Result<PathBuf, String> {
    let trimmed = raw_rel.trim();
    if trimmed.is_empty() {
        return Err("文件路径不能为空".to_string());
    }
    if trimmed.contains('\\') || trimmed.chars().any(char::is_control) {
        return Err(format!("文件路径包含非法字符: `{trimmed}`"));
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!("文件路径禁止绝对路径或目录穿越: `{trimmed}`"));
    }
    let root_canon = root
        .canonicalize()
        .map_err(|e| format!("无法规范化工作区根目录 `{}`: {e}", root.display()))?;
    let joined = root.join(rel);
    let cand_canon = joined
        .canonicalize()
        .map_err(|e| format!("无法访问工作区文件 `{trimmed}`: {e}"))?;
    if !cand_canon.starts_with(&root_canon) {
        return Err(format!("文件路径通过符号链接越出工作区根目录: `{trimmed}`"));
    }
    if !cand_canon.is_file() {
        return Err(format!("路径不是常规文件: `{trimmed}`"));
    }
    Ok(cand_canon)
}

/// 以硬字节上限流式读取异步管道，防止恶意子进程 stdout/stderr 打爆 Worker 内存。
/// 超过上限后仍继续排空至多 `drain_cap` 字节避免子进程阻塞在写管道。
pub async fn read_stream_capped<R: AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    let mut total_read = 0usize;
    let drain_cap = max_bytes.saturating_mul(8).max(1024 * 1024);

    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        total_read = total_read.saturating_add(n);
        if kept.len() < max_bytes {
            let take = (max_bytes - kept.len()).min(n);
            kept.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
        if total_read >= drain_cap {
            break;
        }
    }
    Ok((kept, truncated))
}

/// 自动清理临时目录或文件的异步安全守卫。
pub struct TempPathGuard(pub PathBuf);

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = std::fs::remove_dir_all(&self.0);
        } else if self.0.exists() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::env_allows_host_exec;

    #[test]
    fn host_exec_fails_closed_unless_explicitly_enabled() {
        assert!(!env_allows_host_exec(None));
        assert!(!env_allows_host_exec(Some("")));
        assert!(!env_allows_host_exec(Some("0")));
        assert!(!env_allows_host_exec(Some("false")));
        assert!(!env_allows_host_exec(Some("no")));
        assert!(env_allows_host_exec(Some("1")));
        assert!(env_allows_host_exec(Some(" true ")));
        assert!(env_allows_host_exec(Some("YES")));
    }
}
