#![deny(warnings)]
//! Docker 透明降级快照驱动（无 `runsc` 时启用）。
//!
//! - `Hot → Frozen`：`docker pause`（保留内存页与容器进程，不消耗 CPU）；
//! - `Frozen → Hot`：`docker unpause`（毫秒级解冻）；
//! - `Frozen → Snapshot`：`docker commit <cname> zf-warm:<id8>` 保存容器温层文件系统镜像并 `docker rm -f`
//!   释放全部内存，**诚实标注 `snapshot_kind = docker_warm_commit`**（不含内存进程状态）；
//! - `Snapshot → Hot`：基于 `zf-warm:<id8>` 镜像与原 `/workspace` 卷快速拉起温层容器；
//! - `Detached`：删除容器与温层镜像，保留持久化 `/workspace` 卷与元数据。

use std::path::Path;
use std::process::Stdio;

use flow_protocol::SandboxSpec;
use tokio::process::Command;
use uuid::Uuid;

use crate::EngineError;
use crate::sandbox_docker_spec::docker_lifecycle_op;
use crate::sandbox_driver::{ensure_docker_container, remove_docker_container};

/// 生成温层快照镜像标签名。
pub fn warm_image_tag(sandbox_id: Uuid) -> String {
    format!("zf-warm:{}", &sandbox_id.simple().to_string()[..12])
}

/// 冻结 Docker 容器。
pub async fn docker_freeze(container_name: &str) -> Result<(), EngineError> {
    docker_lifecycle_op(container_name, "pause").await
}

/// 解冻 Docker 容器。
pub async fn docker_unfreeze(container_name: &str) -> Result<(), EngineError> {
    docker_lifecycle_op(container_name, "unpause").await
}

/// 提交容器温层镜像并移除运行中容器以释放全部常驻内存，返回 `(image_tag, size_bytes)`。
pub async fn docker_warm_commit(
    sandbox_id: Uuid,
    container_name: &str,
) -> Result<(String, i64), EngineError> {
    let tag = warm_image_tag(sandbox_id);
    let commit = Command::new("docker")
        .args(["commit", "--pause=true", container_name, &tag])
        .stdin(Stdio::null())
        .output()
        .await?;
    if !commit.status.success() {
        return Err(EngineError::Execution(format!(
            "Docker 温层 commit `{container_name}` 失败: {}",
            String::from_utf8_lossy(&commit.stderr).trim()
        )));
    }
    let size_bytes = Command::new("docker")
        .args(["image", "inspect", "--format", "{{.Size}}", &tag])
        .stdin(Stdio::null())
        .output()
        .await
        .ok()
        .and_then(|o| {
            if o.status.success() {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<i64>()
                    .ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    remove_docker_container(container_name).await;
    Ok((tag, size_bytes))
}

/// 基于温层快照镜像与原 `/workspace` 卷快速拉起 Docker 容器。
pub async fn docker_warm_restore(
    sandbox_id: Uuid,
    container_name: &str,
    warm_image: &str,
    workspace_base: &Path,
    workspace_dir: &Path,
    spec: &SandboxSpec,
) -> Result<String, EngineError> {
    let mut restored_spec = spec.clone();
    restored_spec.image = Some(warm_image.to_string());
    // 温层镜像仅在本地存在，跳过远程 pull。
    restored_spec.pull_policy = flow_protocol::SandboxPullPolicy::Never;
    ensure_docker_container(
        container_name,
        Some(sandbox_id),
        warm_image,
        workspace_base,
        workspace_dir,
        &restored_spec,
    )
    .await
}

/// 分离态清理：删除运行容器与本地温层镜像，保留工作区目录。
pub async fn docker_detach_cleanup(sandbox_id: Uuid, container_name: Option<&str>) {
    if let Some(cname) = container_name
        && !cname.trim().is_empty()
    {
        remove_docker_container(cname).await;
    }
    let tag = warm_image_tag(sandbox_id);
    let _ = Command::new("docker")
        .args(["image", "rm", "-f", &tag])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}
