#![deny(warnings)]
//! gVisor (`runsc`) 四级沙箱原生驱动适配层。
//!
//! 能力探测遵循诚实降级原则：当宿主未安装 `runsc` 时返回不可用，
//! 由上层 [`crate::sandbox_tiered`] 透明回退至 [`crate::sandbox_docker_fallback`] 并明确标注
//! `snapshot_kind = docker_warm_commit`。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::EngineError;

/// gVisor 内存检查点元数据（用于恢复前版本与 CPU 特征兼容性校验）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GvisorCheckpointMeta {
    pub runsc_version: String,
    pub host_arch: String,
    pub image_path: String,
    pub size_bytes: u64,
}

/// 探测宿主是否安装可执行的 `runsc` 二进制。
pub async fn runsc_available() -> bool {
    Command::new("runsc")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// 读取当前宿主 `runsc --version` 摘要。
pub async fn runsc_version() -> Option<String> {
    let out = Command::new("runsc")
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_string())
}

/// 冻结 gVisor 沙箱进程（优先 `runsc pause`，底层等价 `cgroup.freeze`）。
pub async fn gvisor_freeze(container_name: &str) -> Result<(), EngineError> {
    let out = Command::new("runsc")
        .args(["pause", container_name])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(EngineError::Execution(format!(
            "gVisor pause `{container_name}` 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// 解冻 gVisor 沙箱进程。
pub async fn gvisor_unfreeze(container_name: &str) -> Result<(), EngineError> {
    let out = Command::new("runsc")
        .args(["resume", container_name])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(EngineError::Execution(format!(
            "gVisor resume `{container_name}` 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// 计算目录磁盘字节数（用于记录检查点体积）。
fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.filter_map(Result::ok)
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                dir_size_bytes(&path)
            } else {
                entry.metadata().map_or(0, |m| m.len())
            }
        })
        .sum()
}

/// 执行 `runsc checkpoint` 将进程完整内存状态落盘并释放常驻内存。
pub async fn gvisor_checkpoint(
    container_name: &str,
    snapshot_dir: &Path,
) -> Result<GvisorCheckpointMeta, EngineError> {
    tokio::fs::create_dir_all(snapshot_dir).await?;
    let image_path = snapshot_dir.to_string_lossy().into_owned();
    let out = Command::new("runsc")
        .args([
            "checkpoint",
            &format!("--image-path={image_path}"),
            "--leave-running=false",
            container_name,
        ])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(EngineError::Execution(format!(
            "gVisor checkpoint `{container_name}` 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let meta = GvisorCheckpointMeta {
        runsc_version: runsc_version().await.unwrap_or_else(|| "unknown".into()),
        host_arch: std::env::consts::ARCH.to_string(),
        image_path,
        size_bytes: dir_size_bytes(snapshot_dir),
    };
    let meta_path: PathBuf = snapshot_dir.join("checkpoint_meta.json");
    let _ = tokio::fs::write(
        &meta_path,
        serde_json::to_vec_pretty(&meta).unwrap_or_default(),
    )
    .await;
    Ok(meta)
}

/// 校验检查点兼容性并执行 `runsc restore`。
pub async fn gvisor_restore(
    container_name: &str,
    bundle_dir: &Path,
    meta: &GvisorCheckpointMeta,
) -> Result<(), EngineError> {
    if meta.host_arch != std::env::consts::ARCH {
        return Err(EngineError::Domain(format!(
            "gVisor 检查点架构不兼容: snapshot={}, host={}",
            meta.host_arch,
            std::env::consts::ARCH
        )));
    }
    if let Some(cur_ver) = runsc_version().await
        && meta.runsc_version != "unknown"
        && cur_ver != meta.runsc_version
    {
        return Err(EngineError::Domain(format!(
            "gVisor runsc 版本不一致: snapshot={}, host={cur_ver}",
            meta.runsc_version
        )));
    }
    let out = Command::new("runsc")
        .args([
            "restore",
            &format!("--image-path={}", meta.image_path),
            "--bundle",
            &bundle_dir.to_string_lossy(),
            container_name,
        ])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(EngineError::Execution(format!(
            "gVisor restore `{container_name}` 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}
