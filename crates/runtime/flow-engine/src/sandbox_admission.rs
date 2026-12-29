#![deny(warnings)]
//! 沙箱唤醒准入控制与 `Wake-Makes-Room` 并发限流器。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use flow_domain::sandbox_tier::{
    AdmissionDecision, AdmissionThresholds, DEFAULT_WAKE_BUDGET_MS, DemandTracker,
    evaluate_admission,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::EngineError;
use crate::sandbox_reclaim::read_admission_reading;

/// 进程内共享的沙箱恢复并发信号量与热度驱逐追踪器。
#[derive(Clone)]
pub struct SandboxAdmissionController {
    restore_sem: Arc<Semaphore>,
    wake_budget: Duration,
    thresholds: AdmissionThresholds,
    demand: Arc<Mutex<DemandTracker>>,
}

impl Default for SandboxAdmissionController {
    fn default() -> Self {
        Self::new(4, Duration::from_millis(DEFAULT_WAKE_BUDGET_MS))
    }
}

impl SandboxAdmissionController {
    pub fn new(max_concurrent_restores: usize, wake_budget: Duration) -> Self {
        Self {
            restore_sem: Arc::new(Semaphore::new(max_concurrent_restores.max(1))),
            wake_budget,
            thresholds: AdmissionThresholds::default(),
            demand: Arc::new(Mutex::new(DemandTracker::default())),
        }
    }

    /// 记录一次沙箱访问以刷新 EWMA 热度。
    pub fn record_touch(&self, sandbox_id: Uuid) {
        self.demand
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_touch(sandbox_id, Utc::now().timestamp());
    }

    /// 在 `wake_budget` 内获取恢复并发许可。
    pub async fn acquire_restore_permit(&self) -> Result<OwnedSemaphorePermit, EngineError> {
        tokio::time::timeout(self.wake_budget, self.restore_sem.clone().acquire_owned())
            .await
            .map_err(|_| {
                EngineError::Execution(format!(
                    "沙箱唤醒队列等待超时（budget={}ms）",
                    self.wake_budget.as_millis()
                ))
            })?
            .map_err(|_| EngineError::Execution("沙箱恢复信号量已关闭".into()))
    }

    /// 评估当前内存准入；若需腾挪空间则返回按热度升序挑选的待驱逐沙箱 ID 清单。
    pub fn plan_wake_evictions(&self, candidates: &[Uuid]) -> Result<Vec<Uuid>, EngineError> {
        let reading = read_admission_reading();
        match evaluate_admission(reading, candidates.len(), &self.thresholds) {
            AdmissionDecision::Allow => Ok(vec![]),
            AdmissionDecision::EvictAndAllow { target_evict_count } => Ok(self
                .demand
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pick_coldest(candidates, Utc::now().timestamp(), target_evict_count)),
            AdmissionDecision::Reject(msg) => Err(EngineError::Execution(msg)),
        }
    }
}
