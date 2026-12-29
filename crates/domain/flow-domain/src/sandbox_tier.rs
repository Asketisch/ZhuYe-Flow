#![deny(warnings)]
//! 四级沙箱生命周期策略、Senpai/TMO PSI 回收算法、准入与 `Wake-Makes-Room` 需求衰减追踪。
//!
//! 全部为无副作用纯领域逻辑，支持离线单测完整覆盖（无需 `runsc` / Docker / Linux cgroup）。

use std::collections::HashMap;

use flow_protocol::{SandboxIdleTierPolicy, SandboxTier};
use uuid::Uuid;

/// 唤醒并发与单次驱逐上限默认值。
pub const DEFAULT_WAKE_BUDGET_MS: u64 = 2000;
pub const MAX_EVICT_PER_WAKE: usize = 4;
/// EWMA 热度衰减时间常数（秒）。
pub const DEMAND_TAU_SECS: f64 = 30.0;

/// 计算单步空闲降级目标（严格单步推进：`Hot → Frozen → Snapshot → Detached`）。
pub fn evaluate_idle_demotion_step(
    current: SandboxTier,
    idle_secs: u64,
    policy: &SandboxIdleTierPolicy,
) -> Option<SandboxTier> {
    if !policy.auto_tiering_enabled {
        return None;
    }
    match current {
        SandboxTier::Hot if idle_secs >= policy.hot_to_frozen_secs => Some(SandboxTier::Frozen),
        SandboxTier::Frozen if idle_secs >= policy.frozen_to_snapshot_secs => {
            Some(SandboxTier::Snapshot)
        }
        SandboxTier::Snapshot if idle_secs >= policy.snapshot_to_detached_secs => {
            Some(SandboxTier::Detached)
        }
        _ => None,
    }
}

/// Senpai / TMO 风格内存压力反馈回收探针参数。
#[derive(Debug, Clone, Copy)]
pub struct HotReclaimProbe {
    /// 目标 `some avg10` PSI 水位（低于该值时继续保守回收冷页）。
    pub psi_some_target: f64,
    /// 紧急中止阈值（`full avg10` 超过此值立即停止主动回收避免抖动）。
    pub psi_full_abort: f64,
    /// 单轮最大回收字节占比（相对 `current_bytes`）。
    pub max_step_fraction: f64,
    /// 单轮回收上限（字节）。
    pub max_step_bytes: u64,
    /// 最小保留工作集（字节），防止把极小沙箱压空。
    pub floor_bytes: u64,
}

impl Default for HotReclaimProbe {
    fn default() -> Self {
        Self {
            psi_some_target: 1.5,
            psi_full_abort: 0.5,
            max_step_fraction: 0.15,
            max_step_bytes: 128 * 1024 * 1024,
            floor_bytes: 24 * 1024 * 1024,
        }
    }
}

/// 计算本轮建议通过 `memory.reclaim` 回收的冷页字节数（`0` 表示本轮跳过）。
pub fn compute_reclaim_target_bytes(
    current_bytes: u64,
    psi_some_avg10: f64,
    psi_full_avg10: f64,
    probe: &HotReclaimProbe,
) -> u64 {
    if current_bytes <= probe.floor_bytes {
        return 0;
    }
    if psi_full_avg10 >= probe.psi_full_abort || psi_some_avg10 >= probe.psi_some_target {
        return 0;
    }
    let headroom = current_bytes.saturating_sub(probe.floor_bytes);
    let step = ((current_bytes as f64) * probe.max_step_fraction) as u64;
    step.min(probe.max_step_bytes).min(headroom)
}

/// 准入控制阈值。
#[derive(Debug, Clone, Copy)]
pub struct AdmissionThresholds {
    /// 软水位：超过时触发 `Wake-Makes-Room` 驱逐最冷闲置沙箱后再放行。
    pub soft_used_ratio: f64,
    /// 硬水位：即使驱逐后仍高于该值则拒绝新唤醒/创建。
    pub hard_used_ratio: f64,
    /// 最低绝对可用内存（MB）。
    pub min_available_mb: u64,
    /// 单次唤醒允许驱逐的最大闲置沙箱数。
    pub max_evict_per_wake: usize,
}

impl Default for AdmissionThresholds {
    fn default() -> Self {
        Self {
            soft_used_ratio: 0.78,
            hard_used_ratio: 0.92,
            min_available_mb: 256,
            max_evict_per_wake: MAX_EVICT_PER_WAKE,
        }
    }
}

/// 宿主当前内存水位读数。
#[derive(Debug, Clone, Copy)]
pub struct AdmissionReading {
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub psi_mem_full_avg10: f64,
}

impl AdmissionReading {
    pub fn used_ratio(self) -> f64 {
        if self.total_ram_mb == 0 {
            return 0.0;
        }
        let used = self.total_ram_mb.saturating_sub(self.available_ram_mb);
        (used as f64) / (self.total_ram_mb as f64)
    }
}

/// 准入判定结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmissionDecision {
    Allow,
    EvictAndAllow { target_evict_count: usize },
    Reject(String),
}

/// 基于内存水位与闲置候选数量判定是否放行新唤醒/启动。
pub fn evaluate_admission(
    reading: AdmissionReading,
    evictable_candidates: usize,
    thresholds: &AdmissionThresholds,
) -> AdmissionDecision {
    let ratio = reading.used_ratio();
    if reading.available_ram_mb >= thresholds.min_available_mb
        && ratio < thresholds.soft_used_ratio
        && reading.psi_mem_full_avg10 < 1.0
    {
        return AdmissionDecision::Allow;
    }
    if evictable_candidates > 0 && ratio < thresholds.hard_used_ratio {
        let count = evictable_candidates.min(thresholds.max_evict_per_wake.max(1));
        return AdmissionDecision::EvictAndAllow {
            target_evict_count: count,
        };
    }
    if ratio >= thresholds.hard_used_ratio || reading.available_ram_mb < thresholds.min_available_mb
    {
        if evictable_candidates > 0 {
            return AdmissionDecision::EvictAndAllow {
                target_evict_count: evictable_candidates.min(thresholds.max_evict_per_wake.max(1)),
            };
        }
        return AdmissionDecision::Reject(format!(
            "宿主内存余量不足（used={:.1}%, avail={}MB）且无可驱逐闲置沙箱",
            ratio * 100.0,
            reading.available_ram_mb
        ));
    }
    AdmissionDecision::Allow
}

/// 按 EWMA（τ = 30s）追踪每个沙箱近期访问热度，辅助 `Wake-Makes-Room` 选出最冷受害者。
#[derive(Debug, Default)]
pub struct DemandTracker {
    entries: HashMap<Uuid, (f64, i64)>,
}

impl DemandTracker {
    pub fn record_touch(&mut self, sandbox_id: Uuid, now_secs: i64) {
        let decayed = self.score(sandbox_id, now_secs);
        self.entries.insert(sandbox_id, (decayed + 1.0, now_secs));
    }

    pub fn score(&self, sandbox_id: Uuid, now_secs: i64) -> f64 {
        let Some(&(val, last_ts)) = self.entries.get(&sandbox_id) else {
            return 0.0;
        };
        let dt = now_secs.saturating_sub(last_ts) as f64;
        val * (-dt / DEMAND_TAU_SECS).exp()
    }

    /// 从候选列表中按热度升序选出最多 `limit` 个最冷沙箱。
    pub fn pick_coldest(&self, candidates: &[Uuid], now_secs: i64, limit: usize) -> Vec<Uuid> {
        let mut scored: Vec<(Uuid, f64)> = candidates
            .iter()
            .copied()
            .map(|id| (id, self.score(id, now_secs)))
            .collect();
        scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        scored.into_iter().take(limit).map(|(id, _)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_step_idle_demotion_respects_thresholds() {
        let p = SandboxIdleTierPolicy::default();
        assert_eq!(evaluate_idle_demotion_step(SandboxTier::Hot, 59, &p), None);
        assert_eq!(
            evaluate_idle_demotion_step(SandboxTier::Hot, 60, &p),
            Some(SandboxTier::Frozen)
        );
        assert_eq!(
            evaluate_idle_demotion_step(SandboxTier::Frozen, 300, &p),
            Some(SandboxTier::Snapshot)
        );
        assert_eq!(
            evaluate_idle_demotion_step(SandboxTier::Snapshot, 3600, &p),
            Some(SandboxTier::Detached)
        );
        assert_eq!(
            evaluate_idle_demotion_step(SandboxTier::Detached, 99999, &p),
            None
        );
    }

    #[test]
    fn hot_reclaim_stops_on_psi_pressure_and_respects_floor() {
        let probe = HotReclaimProbe::default();
        assert_eq!(
            compute_reclaim_target_bytes(16 * 1024 * 1024, 0.1, 0.0, &probe),
            0
        );
        assert_eq!(
            compute_reclaim_target_bytes(256 * 1024 * 1024, 0.2, 0.8, &probe),
            0
        );
        let step = compute_reclaim_target_bytes(256 * 1024 * 1024, 0.2, 0.0, &probe);
        assert!(step > 0 && step <= probe.max_step_bytes);
    }

    #[test]
    fn admission_and_demand_tracker_evict_coldest_first() {
        let t = AdmissionThresholds::default();
        let ok = AdmissionReading {
            total_ram_mb: 16384,
            available_ram_mb: 8192,
            psi_mem_full_avg10: 0.0,
        };
        assert_eq!(evaluate_admission(ok, 3, &t), AdmissionDecision::Allow);

        let tight = AdmissionReading {
            total_ram_mb: 16384,
            available_ram_mb: 2000,
            psi_mem_full_avg10: 0.2,
        };
        assert_eq!(
            evaluate_admission(tight, 6, &t),
            AdmissionDecision::EvictAndAllow {
                target_evict_count: 4
            }
        );
        let crit = AdmissionReading {
            total_ram_mb: 16384,
            available_ram_mb: 128,
            psi_mem_full_avg10: 2.0,
        };
        assert!(matches!(
            evaluate_admission(crit, 0, &t),
            AdmissionDecision::Reject(_)
        ));

        let mut tracker = DemandTracker::default();
        let hot = Uuid::new_v4();
        let cold = Uuid::new_v4();
        tracker.record_touch(cold, 100);
        tracker.record_touch(hot, 180);
        tracker.record_touch(hot, 190);
        assert_eq!(tracker.pick_coldest(&[hot, cold], 200, 1), vec![cold]);
    }
}
