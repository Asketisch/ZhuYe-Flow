//! Worker 侧 Docker 容器运行控制台处理器（Inspect、Stats、Top、Logs、Runtime 探针、GC 与交互式终端会话）。

use std::path::Path;
use std::process::Stdio;

use chrono::Utc;
use flow_domain::redact_secrets;
use flow_protocol::{
    DockerRuntimeInfo, SandboxGcItem, SandboxGcReport, SandboxLogChunk, SandboxProcessEntry,
    SandboxRuntimeSnapshot, SandboxStatsSample,
};
use tokio::process::Command;

use crate::sandbox_docker_spec::{LABEL_MANAGED, parse_inspect_snapshot};
use crate::sandbox_driver::{remove_docker_container, remove_workspace_dir};
use crate::{EngineError, WorkflowEngine};

/// 探测宿主机 Docker 运行时状态、可用镜像与托管容器数量。
pub async fn probe_docker_runtime(default_image: &str) -> DockerRuntimeInfo {
    let ver_out = Command::new("docker")
        .args(["info", "--format", "{{.ServerVersion}}|{{.Driver}}"])
        .stdin(Stdio::null())
        .output()
        .await;
    let Ok(out) = ver_out else {
        return DockerRuntimeInfo {
            available: false,
            default_image: default_image.to_string(),
            error: Some("未检测到 docker 可执行文件".to_string()),
            checked_at: Some(Utc::now()),
            ..Default::default()
        };
    };
    if !out.status.success() {
        return DockerRuntimeInfo {
            available: false,
            default_image: default_image.to_string(),
            error: Some(String::from_utf8_lossy(&out.stderr).trim().to_string()),
            checked_at: Some(Utc::now()),
            ..Default::default()
        };
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let mut parts = raw.trim().split('|');
    let version = parts.next().map(ToString::to_string);
    let storage_driver = parts.next().map(ToString::to_string);

    let img_out = Command::new("docker")
        .args(["images", "--format", "{{.Repository}}:{{.Tag}}"])
        .stdin(Stdio::null())
        .output()
        .await;
    let local_images: Vec<String> = img_out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains("<none>"))
                .take(100)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let default_image_present = local_images.iter().any(|i| i == default_image);

    let ps_out = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--filter",
            &format!("label={LABEL_MANAGED}=true"),
            "-q",
        ])
        .stdin(Stdio::null())
        .output()
        .await;
    let managed_container_count = ps_out
        .ok()
        .filter(|o| o.status.success())
        .map_or(0, |o| String::from_utf8_lossy(&o.stdout).lines().count());

    DockerRuntimeInfo {
        available: true,
        version,
        storage_driver,
        default_image: default_image.to_string(),
        default_image_present,
        local_images,
        managed_container_count,
        disk_free_bytes: None,
        error: None,
        checked_at: Some(Utc::now()),
    }
}

/// 采集容器脱敏 Inspect 快照。
pub async fn fetch_docker_inspect(
    container_name: &str,
    expected_spec_hash: Option<&str>,
) -> Result<SandboxRuntimeSnapshot, String> {
    let out = Command::new("docker")
        .args(["inspect", container_name])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("执行 docker inspect 失败: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_inspect_snapshot(&String::from_utf8_lossy(&out.stdout), expected_spec_hash)
}

/// 采集单次容器资源占用快照（CPU/内存/网络/IO/PIDs）。
pub async fn sample_docker_stats(container_name: &str) -> Result<SandboxStatsSample, String> {
    let out = Command::new("docker")
        .args([
            "stats",
            "--no-stream",
            "--format",
            "{{json .}}",
            container_name,
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("执行 docker stats 失败: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("解析 stats JSON 失败: {e}"))?;
    let cpu_str = val.get("CPUPerc").and_then(|v| v.as_str()).unwrap_or("0%");
    let mem_str = val
        .get("MemUsage")
        .and_then(|v| v.as_str())
        .unwrap_or("0B / 0B");
    let net_str = val
        .get("NetIO")
        .and_then(|v| v.as_str())
        .unwrap_or("0B / 0B");
    let blk_str = val
        .get("BlockIO")
        .and_then(|v| v.as_str())
        .unwrap_or("0B / 0B");
    let pids = val
        .get("PIDs")
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let (mem_used, mem_limit) = parse_pair_bytes(mem_str);
    let (net_rx, net_tx) = parse_pair_bytes(net_str);
    let (blk_r, blk_w) = parse_pair_bytes(blk_str);
    Ok(SandboxStatsSample {
        cpu_percent: cpu_str
            .trim()
            .trim_end_matches('%')
            .parse::<f64>()
            .unwrap_or(0.0),
        memory_used_bytes: mem_used,
        memory_limit_bytes: mem_limit,
        net_rx_bytes: net_rx,
        net_tx_bytes: net_tx,
        block_read_bytes: blk_r,
        block_write_bytes: blk_w,
        pids,
        workspace_disk_bytes: 0,
        sampled_at: Utc::now(),
    })
}

/// 读取容器内进程列表（`docker top`）。
pub async fn list_docker_top(container_name: &str) -> Result<Vec<SandboxProcessEntry>, String> {
    let out = Command::new("docker")
        .args(["top", container_name, "-eo", "pid,user,pcpu,pmem,args"])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("执行 docker top 失败: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut items = Vec::new();
    for line in text.lines().skip(1) {
        let mut cols = line.split_whitespace();
        if let (Some(pid), Some(user), Some(cpu), Some(mem)) =
            (cols.next(), cols.next(), cols.next(), cols.next())
        {
            let cmd = cols.collect::<Vec<_>>().join(" ");
            items.push(SandboxProcessEntry {
                pid: pid.to_string(),
                user: user.to_string(),
                cpu: cpu.to_string(),
                mem: mem.to_string(),
                command: redact_secrets(&cmd),
            });
        }
    }
    Ok(items)
}

/// 读取脱敏后的容器历史日志（支持 tail 与时间戳）。
pub async fn read_docker_logs(
    container_name: &str,
    tail: usize,
    timestamps: bool,
) -> Result<Vec<SandboxLogChunk>, String> {
    let tail_str = tail.clamp(1, 2000).to_string();
    let mut cmd = Command::new("docker");
    cmd.args(["logs", "--tail", &tail_str]);
    if timestamps {
        cmd.arg("-t");
    }
    let out = cmd
        .arg(container_name)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("执行 docker logs 失败: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let mut chunks = Vec::new();
    for (stream, bytes) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        for line in String::from_utf8_lossy(bytes).lines() {
            chunks.push(SandboxLogChunk {
                stream: stream.to_string(),
                line: redact_secrets(line),
                timestamp: None,
            });
        }
    }
    Ok(chunks)
}

/// 预览或执行沙箱与工作区磁盘回收（GC）。
pub async fn run_sandbox_gc(
    engine: &WorkflowEngine,
    dry_run: bool,
    failed_ttl_hours: i32,
) -> Result<SandboxGcReport, EngineError> {
    let candidates = engine
        .storage()
        .sandboxes()
        .list_gc_candidates(failed_ttl_hours)
        .await?;
    let mut report = SandboxGcReport {
        dry_run,
        ..Default::default()
    };
    for row in candidates {
        let bytes = row
            .workspace_path
            .as_deref()
            .map_or(0, |p| dir_size_bytes(Path::new(p)));
        let target = row
            .container_name
            .clone()
            .or(row.workspace_path.clone())
            .unwrap_or_else(|| row.id.to_string());
        report.items.push(SandboxGcItem {
            sandbox_id: Some(row.id),
            target,
            action: if dry_run { "preview_remove" } else { "remove" }.to_string(),
            reason: "ephemeral_terminal_or_expired_failed".to_string(),
            bytes,
        });
        report.total_items += 1;
        report.total_bytes_reclaimed += bytes;
        if !dry_run {
            if let Some(cname) = row.container_name.as_deref() {
                remove_docker_container(cname).await;
            }
            if let Some(ws) = row.workspace_path.as_deref() {
                remove_workspace_dir(Path::new(ws)).await;
            }
            let _ = engine.storage().sandboxes().mark_destroyed(row.id).await;
        }
    }
    let _ = engine
        .storage()
        .sandbox_console()
        .prune_old_sessions(24)
        .await;
    Ok(report)
}

pub use crate::sandbox_console_sessions::process_pending_console_sessions;

fn parse_pair_bytes(raw: &str) -> (u64, u64) {
    let mut parts = raw.split('/').map(str::trim);
    (
        parse_human_bytes(parts.next().unwrap_or_default()),
        parse_human_bytes(parts.next().unwrap_or_default()),
    )
}

fn parse_human_bytes(raw: &str) -> u64 {
    let s = raw.trim();
    let num_end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num: f64 = s[..num_end].parse().unwrap_or(0.0);
    let unit = s[num_end..].trim().to_ascii_lowercase();
    let mult = match unit.as_str() {
        "b" | "" => 1.0,
        "kb" | "kib" | "k" => 1024.0,
        "mb" | "mib" | "m" => 1024.0 * 1024.0,
        "gb" | "gib" | "g" => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (num * mult) as u64
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for e in entries.flatten() {
        if let Ok(meta) = e.metadata() {
            if meta.is_file() {
                total += meta.len();
            } else if meta.is_dir() {
                total += dir_size_bytes(&e.path());
            }
        }
    }
    total
}
