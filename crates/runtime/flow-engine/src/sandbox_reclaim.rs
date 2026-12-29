#![deny(warnings)]
//! Linux 宿主内存水位、PSI (`memory.pressure`) 与 Senpai/TMO 热回收适配。
//!
//! 在非 Linux、无 cgroup v2 写权限或未启用 zswap 的环境下安全降级为只读采样 / no-op。

use std::path::Path;

use flow_domain::sandbox_tier::{AdmissionReading, HotReclaimProbe, compute_reclaim_target_bytes};
use flow_protocol::WorkerHeadroomSnapshot;

/// 解析 `/proc/meminfo` 中的 `MemTotal` 与 `MemAvailable`（单位：MB）。
fn parse_meminfo_mb(raw: &str) -> (u64, u64) {
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    (total_kb / 1024, avail_kb / 1024)
}

/// 解析 `/proc/pressure/memory` 或 cgroup `memory.pressure` 的 `(some avg10, full avg10)`。
fn parse_psi_avg10(raw: &str) -> (f64, f64) {
    let parse_line = |line: &str| -> f64 {
        line.split_whitespace()
            .find_map(|tok| tok.strip_prefix("avg10="))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    };
    let mut some = 0.0;
    let mut full = 0.0;
    for line in raw.lines() {
        if line.starts_with("some ") {
            some = parse_line(line);
        } else if line.starts_with("full ") {
            full = parse_line(line);
        }
    }
    (some, full)
}

/// 检查内核是否启用了 zswap 压缩内存交换池。
pub fn zswap_available() -> bool {
    let path = Path::new("/sys/module/zswap/parameters/enabled");
    std::fs::read_to_string(path)
        .is_ok_and(|s| s.trim().eq_ignore_ascii_case("y") || s.trim() == "1")
}

/// 采样当前宿主内存与 PSI 压力读数。
pub fn read_admission_reading() -> AdmissionReading {
    let (total_ram_mb, available_ram_mb) =
        std::fs::read_to_string("/proc/meminfo").map_or((0, 0), |s| parse_meminfo_mb(&s));
    let (_, psi_mem_full_avg10) = std::fs::read_to_string("/proc/pressure/memory")
        .map_or((0.0, 0.0), |s| parse_psi_avg10(&s));
    AdmissionReading {
        total_ram_mb,
        available_ram_mb,
        psi_mem_full_avg10,
    }
}

/// 构建完整宿主余量快照（结合数据库分层统计与 `runsc` 可用性）。
pub async fn build_headroom_snapshot(
    hot_count: u64,
    frozen_count: u64,
    snapshot_count: u64,
    detached_count: u64,
) -> WorkerHeadroomSnapshot {
    let (total_ram_mb, available_ram_mb) =
        std::fs::read_to_string("/proc/meminfo").map_or((0, 0), |s| parse_meminfo_mb(&s));
    let (psi_mem_some_avg10, psi_mem_full_avg10) = std::fs::read_to_string("/proc/pressure/memory")
        .map_or((0.0, 0.0), |s| parse_psi_avg10(&s));
    let used_ratio = if total_ram_mb == 0 {
        0.0
    } else {
        (total_ram_mb.saturating_sub(available_ram_mb) as f64) / (total_ram_mb as f64)
    };
    WorkerHeadroomSnapshot {
        total_ram_mb,
        available_ram_mb,
        used_ratio,
        psi_mem_some_avg10,
        psi_mem_full_avg10,
        zswap_available: zswap_available(),
        runsc_available: crate::sandbox_gvisor::runsc_available().await,
        hot_count,
        frozen_count,
        snapshot_count,
        detached_count,
    }
}

/// 尝试对指定 cgroup v2 目录执行一轮 Senpai/TMO 冷页回收（返回实际尝试回收的字节数）。
pub fn try_reclaim_cgroup_memory(cgroup_dir: &Path, probe: &HotReclaimProbe) -> u64 {
    if !zswap_available() {
        return 0;
    }
    let current_bytes = std::fs::read_to_string(cgroup_dir.join("memory.current"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let (psi_some, psi_full) = std::fs::read_to_string(cgroup_dir.join("memory.pressure"))
        .map_or((0.0, 0.0), |s| parse_psi_avg10(&s));
    let target = compute_reclaim_target_bytes(current_bytes, psi_some, psi_full, probe);
    if target == 0 {
        return 0;
    }
    // 无 root/cgroup 写权限时静默跳过，避免在受限容器环境下产生误报错误。
    if std::fs::write(cgroup_dir.join("memory.reclaim"), target.to_string()).is_ok() {
        target
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_meminfo_and_psi() {
        let mem = "MemTotal:       16384000 kB\nMemFree:         2000000 kB\nMemAvailable:    8192000 kB\n";
        assert_eq!(parse_meminfo_mb(mem), (16000, 8000));
        let psi = "some avg10=0.45 avg60=0.20 avg300=0.10 total=12\nfull avg10=0.05 avg60=0.01 avg300=0.00 total=3\n";
        let (some, full) = parse_psi_avg10(psi);
        assert!((some - 0.45).abs() < 1e-6);
        assert!((full - 0.05).abs() < 1e-6);
    }
}
