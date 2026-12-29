//! 沙箱驱动运行时保障：容器化驱动的创建分派收口点。
//!
//! 命令构建分派见 `flow-nodes` 的 `ActiveSandbox::build_exec_command`；
//! 新增容器化驱动（如 k8s pod）时在 `ensure_driver_runtime` 追加分支即可。

use std::path::Path;

use flow_protocol::{SandboxDriver, SandboxSpec};

use super::sandbox::short_id;
use super::{EngineError, sandbox_driver};

/// 需要容器运行时的驱动返回容器元数据；其余驱动返回 `(None, None, 显式镜像)`。
#[allow(clippy::type_complexity)]
pub async fn ensure_driver_runtime(
    driver: SandboxDriver,
    row: &flow_storage::SandboxRow,
    spec: &SandboxSpec,
    workspace_dir: &Path,
    workspace_base: &Path,
    explicit_image: Option<&str>,
) -> Result<(Option<String>, Option<String>, Option<String>), EngineError> {
    if !matches!(driver, SandboxDriver::Docker | SandboxDriver::Gvisor) {
        return Ok((None, None, explicit_image.map(ToString::to_string)));
    }
    let prefix = if row.mode == "persistent" {
        "zf-sbx-p"
    } else {
        "zf-sbx-e"
    };
    let cname = row
        .container_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{prefix}-{}", short_id(row.id)));
    let img = sandbox_driver::resolve_docker_image(explicit_image.or(row.image.as_deref())).await;
    let cid = sandbox_driver::ensure_docker_container(
        &cname,
        Some(row.id),
        &img,
        workspace_base,
        workspace_dir,
        spec,
    )
    .await?;
    Ok((Some(cname), Some(cid), Some(img)))
}

/// 在已就绪的沙盒内按序执行初始化命令列表。
pub async fn execute_init_commands(
    sandbox: &flow_nodes::ActiveSandbox,
    commands: &[String],
    env: &std::collections::BTreeMap<String, String>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), EngineError> {
    if commands.is_empty() {
        return Ok(());
    }
    let scratch_dir = sandbox
        .workspace_dir
        .join(".zhuye_flow_scratch")
        .join("init");
    for cmd in commands {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            continue;
        }
        let outcome = flow_nodes::shell::run_sandboxed_shell_in(
            trimmed,
            &sandbox.workspace_dir,
            &scratch_dir,
            sandbox,
            env,
            std::time::Duration::from_secs(300),
            cancel,
        )
        .await
        .map_err(|e| EngineError::Execution(format!("沙盒初始化命令执行失败: {e}")))?;
        if outcome.exit_code != 0 {
            return Err(EngineError::Execution(format!(
                "沙盒初始化命令 `{trimmed}` 退出码 {}: {}",
                outcome.exit_code,
                outcome.stderr.trim()
            )));
        }
    }
    Ok(())
}

/// 清理并移除沙盒工作区目录。
pub async fn remove_workspace_dir(dir: &Path) {
    if dir.exists() {
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
}
