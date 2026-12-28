//! Docker 沙箱容器参数装配、镜像拉取策略、配置漂移检测与扩展生命周期操作。

use std::process::Stdio;

use flow_domain::{compute_sandbox_spec_hash, validate_sandbox_spec};
use flow_protocol::{
    SandboxDriftPolicy, SandboxMountSpec, SandboxNetworkMode, SandboxPullPolicy,
    SandboxRuntimeSnapshot, SandboxSpec,
};
use tokio::process::Command;

use crate::EngineError;

/// Docker 容器托管标签键名。
pub const LABEL_MANAGED: &str = "zhuye-flow.managed";
pub const LABEL_SANDBOX_ID: &str = "zhuye-flow.sandbox_id";
pub const LABEL_SPEC_HASH: &str = "zhuye-flow.spec_hash";

/// 按 `pull_policy` 确保目标镜像在本地可用。
pub async fn ensure_docker_image(
    image: &str,
    pull_policy: SandboxPullPolicy,
) -> Result<(), EngineError> {
    let exists = Command::new("docker")
        .args(["image", "inspect", image])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());

    match pull_policy {
        SandboxPullPolicy::Never => {
            if !exists {
                return Err(EngineError::Execution(format!(
                    "本地镜像 `{image}` 不存在且拉取策略为 never"
                )));
            }
            Ok(())
        }
        SandboxPullPolicy::IfNotPresent if exists => Ok(()),
        SandboxPullPolicy::IfNotPresent | SandboxPullPolicy::Always => {
            let out = Command::new("docker")
                .args(["pull", image])
                .stdin(Stdio::null())
                .output()
                .await?;
            if !out.status.success() {
                if exists && pull_policy == SandboxPullPolicy::IfNotPresent {
                    return Ok(());
                }
                return Err(EngineError::Execution(format!(
                    "拉取沙箱镜像 `{image}` 失败: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            Ok(())
        }
    }
}

/// 读取现有容器的配置哈希与运行状态，判断是否发生配置漂移。
pub async fn check_container_drift(
    container_name: &str,
    expected_hash: &str,
) -> Option<(String, bool, bool)> {
    let fmt = format!(
        "{{{{.Id}}}}|{{{{.State.Running}}}}|{{{{index .Config.Labels \"{LABEL_SPEC_HASH}\"}}}}"
    );
    let out = Command::new("docker")
        .args(["inspect", "-f", &fmt, container_name])
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let mut parts = raw.trim().split('|');
    let cid = parts.next()?.to_string();
    let running = parts.next().unwrap_or_default() == "true";
    let existing_hash = parts.next().unwrap_or_default();
    let drifted = !existing_hash.is_empty() && existing_hash != expected_hash;
    Some((cid, running, drifted))
}

/// 构建加固后的 `docker run` 参数列表（覆盖非 root、只读根文件系统、挂载、资源配额与网络模式）。
pub fn build_docker_run_args(
    container_name: &str,
    image: &str,
    workspace_mount: &str,
    spec: &SandboxSpec,
    sandbox_id_label: Option<&str>,
    spec_hash_override: Option<&str>,
    egress_network: Option<(&str, &str)>,
) -> Result<Vec<String>, EngineError> {
    validate_sandbox_spec(spec, false).map_err(EngineError::Execution)?;
    let spec_hash =
        spec_hash_override.map_or_else(|| compute_sandbox_spec_hash(spec), ToString::to_string);
    let workdir = spec
        .working_dir
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("/workspace");

    let mut args = vec![
        "run".to_string(),
        "-d".to_string(),
        "--name".to_string(),
        container_name.to_string(),
        "--init".to_string(),
        "--mount".to_string(),
        workspace_mount.to_string(),
        "-w".to_string(),
        workdir.to_string(),
        "--label".to_string(),
        format!("{LABEL_MANAGED}=true"),
        "--label".to_string(),
        format!("{LABEL_SPEC_HASH}={spec_hash}"),
    ];
    if let Some(sid) = sandbox_id_label {
        args.push("--label".to_string());
        args.push(format!("{LABEL_SANDBOX_ID}={sid}"));
    }
    for (k, v) in &spec.labels {
        if !k.starts_with("zhuye-flow.") {
            args.push("--label".to_string());
            args.push(format!("{k}={v}"));
        }
    }

    // 安全加固
    if spec.security.cap_drop.is_empty() {
        args.push("--cap-drop".to_string());
        args.push("ALL".to_string());
    } else {
        for cap in &spec.security.cap_drop {
            args.push("--cap-drop".to_string());
            args.push(cap.clone());
        }
    }
    for cap in &spec.security.cap_add {
        args.push("--cap-add".to_string());
        args.push(cap.clone());
    }
    if spec.security.no_new_privileges {
        args.push("--security-opt".to_string());
        args.push("no-new-privileges".to_string());
    }
    if let Some(seccomp) = spec
        .security
        .seccomp_profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        args.push("--security-opt".to_string());
        args.push(format!("seccomp={seccomp}"));
    }
    if spec.security.read_only_rootfs {
        args.push("--read-only".to_string());
        args.push("--tmpfs".to_string());
        args.push("/tmp:rw,nosuid,size=256m".to_string());
    }
    if let Some(user) = spec
        .security
        .user
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        args.push("--user".to_string());
        args.push(user.to_string());
    }

    // 资源配额
    let pids = spec.pids_limit.unwrap_or(256).max(16);
    args.push("--pids-limit".to_string());
    args.push(pids.to_string());
    if let Some(cpus) = spec.cpu_limit.as_deref().filter(|s| !s.trim().is_empty()) {
        args.push("--cpus".to_string());
        args.push(cpus.trim().to_string());
    }
    let mem_mb = spec.memory_mb.unwrap_or(1024).max(64);
    args.push("--memory".to_string());
    args.push(format!("{mem_mb}m"));
    if let Some(shm) = spec.shm_size_mb {
        args.push("--shm-size".to_string());
        args.push(format!("{}m", shm.max(16)));
    }
    if let Some(gpu) = spec.gpu_count.filter(|n| *n > 0) {
        args.push("--gpus".to_string());
        args.push(gpu.to_string());
    }

    // 额外挂载
    for m in &spec.mounts {
        append_mount_arg(&mut args, m);
    }
    for p in &spec.ports {
        args.push("-p".to_string());
        args.push(format!(
            "127.0.0.1:{}:{}/{}",
            p.host_port, p.container_port, p.protocol
        ));
    }
    for dns in &spec.dns {
        args.push("--dns".to_string());
        args.push(dns.clone());
    }
    for host in &spec.extra_hosts {
        args.push("--add-host".to_string());
        args.push(host.clone());
    }

    // 网络与受控出口代理
    match spec.effective_network_mode() {
        SandboxNetworkMode::None => {
            args.push("--network".to_string());
            args.push("none".to_string());
        }
        SandboxNetworkMode::Allowlist => {
            if let Some((net_name, proxy_url)) = egress_network {
                args.push("--network".to_string());
                args.push(net_name.to_string());
                args.push("-e".to_string());
                args.push(format!("HTTP_PROXY={proxy_url}"));
                args.push("-e".to_string());
                args.push(format!("HTTPS_PROXY={proxy_url}"));
                args.push("-e".to_string());
                args.push(format!("http_proxy={proxy_url}"));
                args.push("-e".to_string());
                args.push(format!("https_proxy={proxy_url}"));
                args.push("-e".to_string());
                args.push("NO_PROXY=localhost,127.0.0.1".to_string());
            } else {
                // 若未配置出口代理则默认 fail-closed 断网，杜绝无限制外网访问。
                args.push("--network".to_string());
                args.push("none".to_string());
            }
        }
        SandboxNetworkMode::Bridge => {
            args.push("--network".to_string());
            args.push("bridge".to_string());
        }
        SandboxNetworkMode::Host => {
            args.push("--network".to_string());
            args.push("host".to_string());
        }
    }

    // 仅注入非敏感明文环境变量键，并剥离动态链接器注入键以防容器内库劫持。
    for (k, v) in &spec.env.plain {
        let upper = k.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "LD_PRELOAD" | "LD_LIBRARY_PATH" | "DYLD_INSERT_LIBRARIES" | "DYLD_LIBRARY_PATH"
        ) {
            continue;
        }
        args.push("-e".to_string());
        args.push(format!("{k}={v}"));
    }

    args.push(image.to_string());
    if spec.entrypoint.is_empty() {
        args.push("sleep".to_string());
        args.push("infinity".to_string());
    } else {
        args.extend(spec.entrypoint.iter().cloned());
    }
    Ok(args)
}

fn append_mount_arg(args: &mut Vec<String>, m: &SandboxMountSpec) {
    match m.kind.as_str() {
        "tmpfs" => {
            args.push("--tmpfs".to_string());
            args.push(format!("{}:rw,nosuid", m.target));
        }
        "bind" => {
            args.push("--mount".to_string());
            let ro = if m.read_only { ",readonly" } else { "" };
            args.push(format!(
                "type=bind,source={},target={}{ro}",
                m.source, m.target
            ));
        }
        _ => {
            args.push("--mount".to_string());
            let ro = if m.read_only { ",readonly" } else { "" };
            args.push(format!(
                "type=volume,source={},target={}{ro}",
                m.source, m.target
            ));
        }
    }
}

/// 根据漂移策略决定复用、重建或拒绝。
pub fn should_recreate_on_drift(
    policy: SandboxDriftPolicy,
    drifted: bool,
) -> Result<bool, EngineError> {
    if !drifted {
        return Ok(false);
    }
    match policy {
        SandboxDriftPolicy::Warn => Ok(false),
        SandboxDriftPolicy::Recreate => Ok(true),
        SandboxDriftPolicy::StrictFail => Err(EngineError::Execution(
            "沙箱配置漂移：当前运行容器与期望配置哈希不一致，请显式执行重建（recreate）"
                .to_string(),
        )),
    }
}

/// 暂停/恢复/重启 Docker 沙箱容器。
pub async fn docker_lifecycle_op(container_name: &str, op: &str) -> Result<(), EngineError> {
    let args: Vec<&str> = match op {
        "pause" => vec!["pause", container_name],
        "unpause" => vec!["unpause", container_name],
        "restart" => vec!["restart", "-t", "5", container_name],
        other => return Err(EngineError::Execution(format!("不支持的容器动作: {other}"))),
    };
    let out = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(EngineError::Execution(format!(
            "docker {op} `{container_name}` 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// 探测新建沙盒容器是否确实进入运行态（用于创建后立即验证并触发幂等清理）。
pub async fn probe_docker_container_running(container_name: &str) -> bool {
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            Command::new("docker")
                .args(["inspect", "-f", "{{.State.Running}}", container_name])
                .stdin(Stdio::null())
                .output(),
        )
        .await,
        Ok(Ok(p)) if p.status.success() && String::from_utf8_lossy(&p.stdout).trim() == "true"
    )
}

/// 将 `docker inspect` JSON 投影为脱敏的 [`SandboxRuntimeSnapshot`]（环境变量仅保留键名）。
pub fn parse_inspect_snapshot(
    raw_json: &str,
    expected_spec_hash: Option<&str>,
) -> Result<SandboxRuntimeSnapshot, String> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw_json).map_err(|e| format!("解析 inspect JSON 失败: {e}"))?;
    let obj = arr
        .first()
        .ok_or_else(|| "inspect 返回空数组".to_string())?;
    let env_keys = obj
        .pointer("/Config/Env")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str())
                .filter_map(|kv| kv.split_once('=').map(|(k, _)| k.to_string()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let labels = obj
        .pointer("/Config/Labels")
        .and_then(|v| v.as_object())
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let actual_hash = obj
        .pointer(&format!("/Config/Labels/{LABEL_SPEC_HASH}"))
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let drifted = match (expected_spec_hash, actual_hash.as_deref()) {
        (Some(exp), Some(act)) if !exp.is_empty() && !act.is_empty() => exp != act,
        _ => false,
    };
    let mounts = obj
        .get("Mounts")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|m| {
                    Some(SandboxMountSpec {
                        source: m
                            .get("Name")
                            .or_else(|| m.get("Source"))?
                            .as_str()?
                            .to_string(),
                        target: m.get("Destination")?.as_str()?.to_string(),
                        read_only: !m.get("RW").and_then(|v| v.as_bool()).unwrap_or(true),
                        kind: m
                            .get("Type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("volume")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(SandboxRuntimeSnapshot {
        container_id: obj
            .get("Id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        container_name: obj
            .get("Name")
            .and_then(|v| v.as_str())
            .map(|s| s.trim_start_matches('/').to_string()),
        state: obj
            .pointer("/State/Status")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        health_status: obj
            .pointer("/State/Health/Status")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| {
                let running = obj
                    .pointer("/State/Running")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                Some(if running { "healthy" } else { "unknown" }.to_string())
            }),
        oom_killed: obj
            .pointer("/State/OOMKilled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        restart_count: obj
            .get("RestartCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32,
        exit_code: obj.pointer("/State/ExitCode").and_then(|v| v.as_i64()),
        image_digest: obj
            .get("Image")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        spec_hash: actual_hash,
        drifted,
        network_mode: obj
            .pointer("/HostConfig/NetworkMode")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        user: obj
            .pointer("/Config/User")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        read_only_rootfs: obj
            .pointer("/HostConfig/ReadonlyRootfs")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        mounts,
        env_keys,
        labels,
        started_at: obj
            .pointer("/State/StartedAt")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&chrono::Utc)),
        probed_at: Some(chrono::Utc::now()),
    })
}
