#![deny(warnings)]
//! 外部 Agent CLI 子进程环境清洗与私有 `HOME` 沙箱隔离。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// RAII 临时文件清理守卫：无论任务正常完成、取消、超时还是 panic，退出作用域自动删除敏感临时文件。
pub struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    /// 接管指定临时路径的生命周期。
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// 获取内部路径引用。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 准备干净隔离的子进程环境（阻断宿主 `~/.ssh` / 凭据污染，同时保留必要代理与语言设置）。
pub fn build_scrubbed_env(
    isolated_home: &Path,
    extra_env: &BTreeMap<String, String>,
    gate_file: &Path,
    route_file: &Path,
) -> std::io::Result<BTreeMap<String, String>> {
    let xdg_cfg = isolated_home.join(".config");
    let xdg_data = isolated_home.join(".local").join("share");
    let tmp_dir = isolated_home.join(".tmp");
    std::fs::create_dir_all(&xdg_cfg)?;
    std::fs::create_dir_all(&xdg_data)?;
    std::fs::create_dir_all(&tmp_dir)?;

    let mut env = BTreeMap::new();
    for safe_key in [
        "PATH",
        "LANG",
        "LC_ALL",
        "TERM",
        "TZ",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
    ] {
        if let Ok(val) = std::env::var(safe_key)
            && !val.is_empty()
        {
            env.insert(safe_key.to_string(), val);
        }
    }

    env.insert(
        "HOME".to_string(),
        isolated_home.to_string_lossy().into_owned(),
    );
    env.insert(
        "XDG_CONFIG_HOME".to_string(),
        xdg_cfg.to_string_lossy().into_owned(),
    );
    env.insert(
        "XDG_DATA_HOME".to_string(),
        xdg_data.to_string_lossy().into_owned(),
    );
    env.insert("TMPDIR".to_string(), tmp_dir.to_string_lossy().into_owned());
    env.insert(
        "ZHUYE_FLOW_GATE_FILE".to_string(),
        gate_file.to_string_lossy().into_owned(),
    );
    env.insert(
        "ZHUYE_FLOW_ROUTE_FILE".to_string(),
        route_file.to_string_lossy().into_owned(),
    );

    // 仅显式叠加当前 Run 允许透传的已解密环境变量
    for (k, v) in extra_env {
        env.insert(k.clone(), v.clone());
    }

    Ok(env)
}

/// 查找配套的 `flow-gate-mcp` 可执行文件路径。
pub fn resolve_gate_mcp_bin() -> PathBuf {
    if let Ok(explicit) = std::env::var("ZHUYE_FLOW_GATE_MCP_BIN")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("flow-gate-mcp");
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("flow-gate-mcp")
}
