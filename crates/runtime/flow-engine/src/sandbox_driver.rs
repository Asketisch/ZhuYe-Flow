#![deny(warnings)]
//! 沙箱物理驱动执行器：封装 Docker 容器启停、OS 沙箱能力探测与 CoW 工作区派生。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use flow_nodes::ActiveSandbox;
use flow_nodes::shell::run_sandboxed_shell_in;
use flow_protocol::{SandboxDriver, SandboxSpec};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use zhuye_sandbox::OsSandbox;

use crate::EngineError;

/// 默认沙箱容器镜像名称。
pub const DEFAULT_SANDBOX_IMAGE: &str = "zhuye-flow-sandbox:latest";
/// 兜底轻量容器镜像（当默认定制镜像尚未构建时自动回退）。
const FALLBACK_SANDBOX_IMAGE: &str = "debian:bookworm-slim";

/// 探测本机 Docker 守护进程是否可用。
pub async fn docker_available() -> bool {
    let mut cmd = Command::new("docker");
    cmd.args(["info", "--format", "{{.ServerVersion}}"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(
        tokio::time::timeout(Duration::from_secs(3), cmd.status()).await,
        Ok(Ok(st)) if st.success()
    )
}

/// 探测当前环境是否支持进程外/内 OS 沙箱（macOS Seatbelt / Linux Landlock）。
pub fn os_sandbox_available(probe_dir: &Path) -> bool {
    OsSandbox::resolve(Some(true), vec![probe_dir.to_path_buf()], false)
        .enforce_or_fail()
        .is_ok()
}

/// 根据用户声明、镜像配置与宿主机能力解析实际落地的沙箱驱动（严禁静默降级为无沙箱直通）。
pub async fn resolve_effective_driver(
    requested: SandboxDriver,
    has_explicit_image: bool,
    isolated_workspace: bool,
    probe_dir: &Path,
) -> Result<SandboxDriver, EngineError> {
    match requested {
        SandboxDriver::Passthrough => Ok(SandboxDriver::Passthrough),
        SandboxDriver::OsSandbox => {
            if os_sandbox_available(probe_dir) {
                Ok(SandboxDriver::OsSandbox)
            } else {
                Err(EngineError::Execution(
                    "OS 沙箱驱动不可用（macOS 需 sandbox-exec，Linux 需 Landlock ABI v3+）；可改用 docker 或显式 passthrough"
                        .to_string(),
                ))
            }
        }
        SandboxDriver::Cow => {
            if os_sandbox_available(probe_dir) {
                Ok(SandboxDriver::Cow)
            } else if docker_available().await {
                Ok(SandboxDriver::Docker)
            } else {
                Err(EngineError::Execution(
                    "CoW 隔离沙箱要求底层 OS 沙箱或 Docker 可用".to_string(),
                ))
            }
        }
        SandboxDriver::Docker => {
            if docker_available().await {
                Ok(SandboxDriver::Docker)
            } else {
                Err(EngineError::Execution(
                    "Docker 沙箱驱动不可用：未检测到运行中的 Docker 守护进程或 /var/run/docker.sock"
                        .to_string(),
                ))
            }
        }
        SandboxDriver::Auto => {
            if let Ok(env_drv) = std::env::var("ZHUYE_FLOW_DEFAULT_SANDBOX_DRIVER")
                && let Some(parsed) = SandboxDriver::parse(&env_drv)
                && parsed != SandboxDriver::Auto
            {
                return Box::pin(resolve_effective_driver(
                    parsed,
                    has_explicit_image,
                    isolated_workspace,
                    probe_dir,
                ))
                .await;
            }
            if has_explicit_image && docker_available().await {
                return Ok(SandboxDriver::Docker);
            }
            if os_sandbox_available(probe_dir) {
                return Ok(if isolated_workspace {
                    SandboxDriver::Cow
                } else {
                    SandboxDriver::OsSandbox
                });
            }
            if docker_available().await {
                return Ok(SandboxDriver::Docker);
            }
            Err(EngineError::Execution(
                "当前运行环境未就绪任何强隔离沙箱（OS Seatbelt/Landlock 与 Docker 均不可用）；如确需本地直通请显式配置 driver = \"passthrough\""
                    .to_string(),
            ))
        }
    }
}

/// 解析 Docker 沙箱容器使用的基础镜像。
pub async fn resolve_docker_image(explicit: Option<&str>) -> String {
    if let Some(img) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return img.to_string();
    }
    if let Ok(env_img) = std::env::var("ZHUYE_FLOW_SANDBOX_IMAGE")
        && !env_img.trim().is_empty()
    {
        let trimmed = env_img.trim().to_string();
        if docker_image_exists(&trimmed).await {
            return trimmed;
        }
        if docker_image_exists(FALLBACK_SANDBOX_IMAGE).await {
            return FALLBACK_SANDBOX_IMAGE.to_string();
        }
        return trimmed;
    }
    if docker_image_exists(DEFAULT_SANDBOX_IMAGE).await {
        DEFAULT_SANDBOX_IMAGE.to_string()
    } else {
        // 修复原因：`zhuye-flow-sandbox:latest` 为本地定制镜像，未发布至公网仓库；
        // 当本机尚未构建该镜像时统一回退至可公网拉取的轻量兜底镜像 `debian:bookworm-slim`。
        FALLBACK_SANDBOX_IMAGE.to_string()
    }
}

async fn docker_image_exists(image: &str) -> bool {
    let mut cmd = Command::new("docker");
    cmd.args(["image", "inspect", image])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(cmd.status().await, Ok(st) if st.success())
}

async fn detect_container_mount(workspace_base: &Path) -> Option<(Option<String>, Option<String>)> {
    let hostname = tokio::fs::read_to_string("/etc/hostname").await.ok()?;
    let self_id = hostname.trim();
    if self_id.is_empty() {
        return None;
    }
    let target = workspace_base.to_string_lossy().into_owned();
    let out = Command::new("docker")
        .args([
            "inspect",
            self_id,
            "--format",
            "{{range .Mounts}}{{.Type}}|{{.Name}}|{{.Source}}|{{.Destination}}\n{{end}}",
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() == 4 && parts[3].trim() == target {
            let kind = parts[0].trim();
            let vol_name = parts[1].trim();
            let host_src = parts[2].trim();
            if kind == "volume" && !vol_name.is_empty() {
                return Some((Some(vol_name.to_string()), None));
            }
            if !host_src.is_empty() {
                return Some((None, Some(host_src.to_string())));
            }
        }
    }
    None
}

async fn resolve_docker_mount_spec(
    workspace_base: &Path,
    workspace_dir: &Path,
) -> Result<String, EngineError> {
    let rel = workspace_dir
        .strip_prefix(workspace_base)
        .unwrap_or(workspace_dir);
    let rel_str = rel
        .to_string_lossy()
        .trim_start_matches('/')
        .replace('\\', "/");

    if let Ok(host_root) = std::env::var("ZHUYE_FLOW_HOST_WORKSPACE_ROOT")
        && !host_root.trim().is_empty()
    {
        let joined = Path::new(host_root.trim()).join(&rel_str);
        return Ok(format!(
            "type=bind,source={},target=/workspace",
            joined.to_string_lossy()
        ));
    }

    if Path::new("/.dockerenv").exists() {
        if let Ok(vol) = std::env::var("ZHUYE_FLOW_DOCKER_VOLUME")
            && !vol.trim().is_empty()
        {
            return Ok(format!(
                "type=volume,source={},target=/workspace,volume-subpath={}",
                vol.trim(),
                if rel_str.is_empty() { "." } else { &rel_str }
            ));
        }
        if let Some((vol_opt, bind_opt)) = detect_container_mount(workspace_base).await {
            if let Some(vol) = vol_opt {
                return Ok(format!(
                    "type=volume,source={vol},target=/workspace,volume-subpath={}",
                    if rel_str.is_empty() { "." } else { &rel_str }
                ));
            }
            if let Some(host_src) = bind_opt {
                let joined = Path::new(&host_src).join(&rel_str);
                return Ok(format!(
                    "type=bind,source={},target=/workspace",
                    joined.to_string_lossy()
                ));
            }
        }
    }

    let abs = tokio::fs::canonicalize(workspace_dir)
        .await
        .unwrap_or_else(|_| workspace_dir.to_path_buf());
    Ok(format!(
        "type=bind,source={},target=/workspace",
        abs.to_string_lossy()
    ))
}

/// 确保目标 Docker 沙盒容器已创建并处于运行中，返回容器 ID。
pub async fn ensure_docker_container(
    container_name: &str,
    sandbox_id: Option<uuid::Uuid>,
    image: &str,
    workspace_base: &Path,
    workspace_dir: &Path,
    spec: &SandboxSpec,
) -> Result<String, EngineError> {
    tokio::fs::create_dir_all(workspace_dir).await?;
    let expected_hash = flow_domain::compute_sandbox_spec_hash(spec);

    if let Some((cid, running, drifted)) =
        crate::sandbox_docker_spec::check_container_drift(container_name, &expected_hash).await
    {
        let mut recreate =
            crate::sandbox_docker_spec::should_recreate_on_drift(spec.drift_policy, drifted)?;
        // Allowlist 容器重启或 Worker 重启后若宿主机出口代理已失效，须重建容器以刷新代理端口与环境变量。
        if !running
            && spec.effective_network_mode() == flow_protocol::SandboxNetworkMode::Allowlist
            && !crate::sandbox_egress::is_proxy_active(container_name)
        {
            recreate = true;
        }
        if !recreate {
            if !running {
                let start_out = Command::new("docker")
                    .args(["start", container_name])
                    .stdin(Stdio::null())
                    .output()
                    .await?;
                if !start_out.status.success() {
                    return Err(EngineError::Execution(format!(
                        "启动沙盒容器 `{container_name}` 失败: {}",
                        String::from_utf8_lossy(&start_out.stderr).trim()
                    )));
                }
            }
            return Ok(cid);
        }
        remove_docker_container(container_name).await;
    }

    crate::sandbox_docker_spec::ensure_docker_image(image, spec.pull_policy).await?;
    let mount_spec = resolve_docker_mount_spec(workspace_base, workspace_dir).await?;
    let mut effective_spec = spec.clone();
    #[cfg(unix)]
    if effective_spec.security.user.as_deref() == Some("1000:1000")
        && mount_spec.starts_with("type=bind,")
        && std::env::var("ZHUYE_FLOW_DOCKER_USER").is_err()
        && let Ok(meta) = std::fs::metadata(workspace_dir)
    {
        use std::os::unix::fs::MetadataExt;
        let uid = meta.uid();
        let gid = meta.gid();
        if uid != 0 && uid != 1000 {
            effective_spec.security.user = Some(format!("{uid}:{gid}"));
        }
    }
    let egress_pair = if effective_spec.effective_network_mode()
        == flow_protocol::SandboxNetworkMode::Allowlist
    {
        crate::sandbox_egress::ensure_egress_network_and_proxy(
            container_name,
            &effective_spec.allowed_domains,
            None,
        )
        .await
    } else {
        None
    };
    let egress_ref = egress_pair
        .as_ref()
        .map(|(net, url)| (net.as_str(), url.as_str()));
    let sid_str = sandbox_id.map(|id| id.to_string());
    let run_args = crate::sandbox_docker_spec::build_docker_run_args(
        container_name,
        image,
        &mount_spec,
        &effective_spec,
        sid_str.as_deref(),
        Some(&expected_hash),
        egress_ref,
    )?;

    let out = Command::new("docker")
        .args(&run_args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        if egress_pair.is_some() {
            crate::sandbox_egress::cleanup_egress_for_container(container_name).await;
        }
        return Err(EngineError::Execution(format!(
            "创建沙盒容器 `{container_name}` (image={image}) 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let cid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !crate::sandbox_docker_spec::probe_docker_container_running(container_name).await {
        remove_docker_container(container_name).await;
        return Err(EngineError::Execution(format!(
            "沙盒容器 `{container_name}` 启动后健康探针未通过，已执行幂等清理"
        )));
    }
    Ok(cid)
}

/// 停止 Docker 沙盒容器（保留工作区卷与容器层，用于常驻沙盒停止或即用沙盒挂起）。
pub async fn stop_docker_container(container_name: &str) {
    crate::sandbox_egress::stop_egress_proxy(container_name);
    let _ = Command::new("docker")
        .args(["stop", "-t", "2", container_name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}

/// 强制删除 Docker 沙盒容器并清理其专属出口隔离网络。
pub async fn remove_docker_container(container_name: &str) {
    let _ = Command::new("docker")
        .args(["rm", "-f", container_name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    crate::sandbox_egress::cleanup_egress_for_container(container_name).await;
}

/// 以平台优先 CoW 策略（macOS `cp -Rc` / Linux `cp --reflink=auto` / 递归复制）克隆源工作区。
pub async fn clone_workspace_cow(src_dir: &Path, dst_dir: &Path) -> Result<(), EngineError> {
    tokio::fs::create_dir_all(dst_dir).await?;
    if !src_dir.exists() {
        return Ok(());
    }
    let mut rd = tokio::fs::read_dir(src_dir).await?;
    while let Some(entry) = rd.next_entry().await? {
        let name = entry.file_name();
        if name == ".zhuye_flow_scratch" {
            continue;
        }
        let src_item = entry.path();
        let dst_item = dst_dir.join(&name);

        #[cfg(target_os = "macos")]
        {
            let ok = Command::new("cp")
                .args(["-Rc"])
                .arg(&src_item)
                .arg(&dst_item)
                .status()
                .await
                .is_ok_and(|s| s.success());
            if ok {
                continue;
            }
        }
        #[cfg(target_os = "linux")]
        {
            let ok = Command::new("cp")
                .args(["-a", "--reflink=auto"])
                .arg(&src_item)
                .arg(&dst_item)
                .status()
                .await
                .is_ok_and(|s| s.success());
            if ok {
                continue;
            }
        }
        copy_recursive(&src_item, &dst_item).await?;
    }
    Ok(())
}

fn copy_recursive<'a>(
    src: &'a Path,
    dst: &'a Path,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), EngineError>> + Send + 'a>> {
    Box::pin(async move {
        let meta = tokio::fs::symlink_metadata(src).await?;
        if meta.is_dir() {
            tokio::fs::create_dir_all(dst).await?;
            let mut rd = tokio::fs::read_dir(src).await?;
            while let Some(entry) = rd.next_entry().await? {
                if entry.file_name() == ".zhuye_flow_scratch" {
                    continue;
                }
                copy_recursive(&entry.path(), &dst.join(entry.file_name())).await?;
            }
        } else if meta.is_file() {
            if let Some(parent) = dst.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::copy(src, dst).await?;
        }
        Ok(())
    })
}

/// 在已就绪的沙盒内按序执行初始化命令列表。
pub async fn execute_init_commands(
    sandbox: &ActiveSandbox,
    commands: &[String],
    env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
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
        let outcome = run_sandboxed_shell_in(
            trimmed,
            &sandbox.workspace_dir,
            &scratch_dir,
            sandbox,
            env,
            Duration::from_secs(300),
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
