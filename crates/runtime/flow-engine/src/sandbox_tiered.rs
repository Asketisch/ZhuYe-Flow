#![deny(warnings)]
//! 四级沙箱快照统一生命周期编排（`Hot ↔ Frozen ↔ Snapshot ↔ Detached`）。
//!
//! 驱动选择：
//! - 宿主存在 `runsc` 且沙箱驱动为 `Gvisor` 时走内存级 Checkpoint/Restore（`gvisor_mem_checkpoint`）；
//! - 否则透明降级为 Docker `pause/unpause` + `docker commit` 温层镜像（诚实标注 `docker_warm_commit`）。

use std::path::PathBuf;
use std::time::Instant;

use chrono::Utc;
use flow_domain::sandbox_tier::evaluate_idle_demotion_step;
use flow_protocol::{
    SandboxDriver, SandboxIdleTierPolicy, SandboxSnapshotKind, SandboxSpec, SandboxStatus,
    SandboxTier,
};
use flow_storage::{SandboxTierStateRow, UpdateSandboxTierParams};
use serde_json::json;
use uuid::Uuid;

use crate::sandbox_admission::SandboxAdmissionController;
use crate::sandbox_docker_fallback::{
    docker_detach_cleanup, docker_freeze, docker_unfreeze, docker_warm_commit, docker_warm_restore,
};
use crate::sandbox_driver::ensure_docker_container;
use crate::sandbox_gvisor::{
    GvisorCheckpointMeta, gvisor_checkpoint, gvisor_freeze, gvisor_restore, gvisor_unfreeze,
    runsc_available,
};
use crate::{EngineError, WorkflowEngine};

/// 返回进程级共享的沙箱恢复准入控制器与需求热度追踪器。
pub fn shared_admission() -> &'static SandboxAdmissionController {
    static ADMISSION: std::sync::OnceLock<SandboxAdmissionController> = std::sync::OnceLock::new();
    ADMISSION.get_or_init(SandboxAdmissionController::default)
}

fn snapshot_dir_for(engine: &WorkflowEngine, sandbox_id: Uuid) -> PathBuf {
    engine
        .config()
        .workspace_base
        .join("sandboxes")
        .join("snapshots")
        .join(sandbox_id.to_string())
}

fn resolve_ws_dir(engine: &WorkflowEngine, row: &SandboxTierStateRow) -> PathBuf {
    row.workspace_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || {
                engine
                    .config()
                    .workspace_base
                    .join("sandboxes")
                    .join(&row.mode)
                    .join(row.sandbox_id.to_string())
            },
            PathBuf::from,
        )
}

/// 冻结沙箱（`Hot → Frozen`）。
pub async fn freeze_sandbox(
    engine: &WorkflowEngine,
    row: &SandboxTierStateRow,
    reason: &str,
) -> Result<(), EngineError> {
    let cname = row
        .container_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| EngineError::Domain("沙箱尚无运行容器，无法冻结".into()))?;
    let use_gvisor = row.driver == SandboxDriver::Gvisor.as_str() && runsc_available().await;
    if use_gvisor {
        gvisor_freeze(cname).await?;
    } else {
        docker_freeze(cname).await?;
    }
    engine
        .storage()
        .sandboxes_tier()
        .set_tier_state(UpdateSandboxTierParams {
            sandbox_id: row.sandbox_id,
            tier: SandboxTier::Frozen.as_str(),
            status: SandboxStatus::Frozen.as_str(),
            snapshot_uri: None,
            snapshot_kind: None,
            snapshot_size_bytes: None,
            snapshot_meta: None,
            last_wake_latency_ms: None,
            clear_container: false,
            clear_snapshot: false,
        })
        .await?;
    let _ = engine
        .storage()
        .sandboxes_tier()
        .record_tier_event(
            row.sandbox_id,
            Some(&row.tier),
            SandboxTier::Frozen.as_str(),
            None,
            None,
            None,
            reason,
        )
        .await;
    Ok(())
}

/// 生成快照并释放常驻内存（`Hot/Frozen → Snapshot`）。
pub async fn snapshot_sandbox(
    engine: &WorkflowEngine,
    row: &SandboxTierStateRow,
    reason: &str,
) -> Result<SandboxSnapshotKind, EngineError> {
    let cname = row
        .container_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| EngineError::Domain("沙箱尚无运行容器，无法制作快照".into()))?;
    let use_gvisor = row.driver == SandboxDriver::Gvisor.as_str() && runsc_available().await;
    let (kind, uri, size_bytes, meta_json) = if use_gvisor {
        let dir = snapshot_dir_for(engine, row.sandbox_id);
        let meta = gvisor_checkpoint(cname, &dir).await?;
        (
            SandboxSnapshotKind::GvisorMemCheckpoint,
            dir.to_string_lossy().into_owned(),
            meta.size_bytes as i64,
            json!(meta),
        )
    } else {
        let (tag, bytes) = docker_warm_commit(row.sandbox_id, cname).await?;
        (
            SandboxSnapshotKind::DockerWarmCommit,
            tag,
            bytes,
            json!({ "fallback_reason": if row.driver == "gvisor" { "runsc_unavailable" } else { "docker_driver" } }),
        )
    };
    engine
        .storage()
        .sandboxes_tier()
        .set_tier_state(UpdateSandboxTierParams {
            sandbox_id: row.sandbox_id,
            tier: SandboxTier::Snapshot.as_str(),
            status: SandboxStatus::Snapshotted.as_str(),
            snapshot_uri: Some(&uri),
            snapshot_kind: Some(kind.as_str()),
            snapshot_size_bytes: Some(size_bytes),
            snapshot_meta: Some(&meta_json),
            last_wake_latency_ms: None,
            clear_container: true,
            clear_snapshot: false,
        })
        .await?;
    let _ = engine
        .storage()
        .sandboxes_tier()
        .record_tier_event(
            row.sandbox_id,
            Some(&row.tier),
            SandboxTier::Snapshot.as_str(),
            Some(kind.as_str()),
            None,
            Some(size_bytes),
            reason,
        )
        .await;
    Ok(kind)
}

/// 销毁容器与快照镜像但保留持久化 `/workspace` 卷（`Snapshot/Frozen/Hot → Detached`）。
pub async fn detach_sandbox(
    engine: &WorkflowEngine,
    row: &SandboxTierStateRow,
    reason: &str,
) -> Result<(), EngineError> {
    docker_detach_cleanup(row.sandbox_id, row.container_name.as_deref()).await;
    let snap_dir = snapshot_dir_for(engine, row.sandbox_id);
    if snap_dir.exists() {
        let _ = tokio::fs::remove_dir_all(&snap_dir).await;
    }
    engine
        .storage()
        .sandboxes_tier()
        .set_tier_state(UpdateSandboxTierParams {
            sandbox_id: row.sandbox_id,
            tier: SandboxTier::Detached.as_str(),
            status: SandboxStatus::Detached.as_str(),
            snapshot_uri: None,
            snapshot_kind: None,
            snapshot_size_bytes: Some(0),
            snapshot_meta: None,
            last_wake_latency_ms: None,
            clear_container: true,
            clear_snapshot: true,
        })
        .await?;
    let _ = engine
        .storage()
        .sandboxes_tier()
        .record_tier_event(
            row.sandbox_id,
            Some(&row.tier),
            SandboxTier::Detached.as_str(),
            None,
            None,
            Some(0),
            reason,
        )
        .await;
    Ok(())
}

/// 确保沙箱回到热态（`Frozen/Snapshot/Detached → Hot`），包含准入检查与 `Wake-Makes-Room` 驱逐。
pub async fn ensure_sandbox_hot(
    engine: &WorkflowEngine,
    admission: &SandboxAdmissionController,
    sandbox_id: Uuid,
    spec: &SandboxSpec,
) -> Result<i32, EngineError> {
    let Some(row) = engine
        .storage()
        .sandboxes_tier()
        .get_tier_state(sandbox_id)
        .await?
    else {
        return Ok(0);
    };
    admission.record_touch(sandbox_id);
    let tier = SandboxTier::parse(&row.tier).unwrap_or(SandboxTier::Hot);
    if tier == SandboxTier::Hot && row.status != SandboxStatus::WakeRequested.as_str() {
        return Ok(0);
    }

    let _permit = admission.acquire_restore_permit().await?;
    // Wake-Makes-Room：仅在水位高于软阈值时驱逐最冷非活跃沙箱（最多 4 个）。
    let evictables = engine
        .storage()
        .sandboxes_tier()
        .list_evictable(sandbox_id)
        .await
        .unwrap_or_default();
    let evict_ids: Vec<Uuid> = evictables.iter().map(|e| e.sandbox_id).collect();
    for victim_id in admission.plan_wake_evictions(&evict_ids)? {
        if let Some(victim) = evictables.iter().find(|e| e.sandbox_id == victim_id) {
            let _ = if victim.tier == SandboxTier::Hot.as_str() {
                freeze_sandbox(engine, victim, "wake_makes_room").await
            } else {
                snapshot_sandbox(engine, victim, "wake_makes_room")
                    .await
                    .map(|_| ())
            };
        }
    }

    let t0 = Instant::now();
    let ws = resolve_ws_dir(engine, &row);
    let default_cname = format!(
        "{}-{}",
        if row.mode == "persistent" {
            "zf-sbx-p"
        } else {
            "zf-sbx-e"
        },
        crate::sandbox::short_id(sandbox_id)
    );
    let cname = row.container_name.as_deref().unwrap_or(&default_cname);
    match tier {
        SandboxTier::Frozen => {
            if row.driver == SandboxDriver::Gvisor.as_str() && runsc_available().await {
                gvisor_unfreeze(cname).await?;
            } else {
                docker_unfreeze(cname).await?;
            }
        }
        SandboxTier::Snapshot => {
            let restored = if row.snapshot_kind.as_deref()
                == Some(SandboxSnapshotKind::GvisorMemCheckpoint.as_str())
                && runsc_available().await
                && let Ok(meta) =
                    serde_json::from_value::<GvisorCheckpointMeta>(row.snapshot_meta.clone())
            {
                gvisor_restore(cname, &ws, &meta).await.is_ok()
            } else {
                false
            };
            if !restored {
                let warm_img = row.snapshot_uri.as_deref().filter(|s| {
                    row.snapshot_kind.as_deref() == Some("docker_warm_commit") && !s.is_empty()
                });
                if let Some(tag) = warm_img {
                    docker_warm_restore(
                        sandbox_id,
                        cname,
                        tag,
                        &engine.config().workspace_base,
                        &ws,
                        spec,
                    )
                    .await?;
                } else {
                    let img = crate::sandbox_driver::resolve_docker_image(
                        spec.image.as_deref().or(row.image.as_deref()),
                    )
                    .await;
                    ensure_docker_container(
                        cname,
                        Some(sandbox_id),
                        &img,
                        &engine.config().workspace_base,
                        &ws,
                        spec,
                    )
                    .await?;
                }
            }
        }
        SandboxTier::Detached | SandboxTier::Hot => {
            let img = crate::sandbox_driver::resolve_docker_image(
                spec.image.as_deref().or(row.image.as_deref()),
            )
            .await;
            ensure_docker_container(
                cname,
                Some(sandbox_id),
                &img,
                &engine.config().workspace_base,
                &ws,
                spec,
            )
            .await?;
        }
    }
    let latency_ms = t0.elapsed().as_millis().min(i32::MAX as u128) as i32;
    engine
        .storage()
        .sandboxes_tier()
        .set_tier_state(UpdateSandboxTierParams {
            sandbox_id,
            tier: SandboxTier::Hot.as_str(),
            status: SandboxStatus::Ready.as_str(),
            snapshot_uri: None,
            snapshot_kind: None,
            snapshot_size_bytes: None,
            snapshot_meta: None,
            last_wake_latency_ms: Some(latency_ms),
            clear_container: false,
            clear_snapshot: false,
        })
        .await?;
    let _ = engine
        .storage()
        .sandboxes_tier()
        .record_tier_event(
            sandbox_id,
            Some(&row.tier),
            SandboxTier::Hot.as_str(),
            row.snapshot_kind.as_deref(),
            Some(latency_ms),
            None,
            "wake",
        )
        .await;
    Ok(latency_ms)
}

/// 后台巡检：处理显式 `*_requested` 分级命令及基于 `idle_tier_policy` 的单步自动降级。
pub async fn reconcile_tier_transitions(
    engine: &WorkflowEngine,
    admission: &SandboxAdmissionController,
) -> Result<(), EngineError> {
    let candidates = engine
        .storage()
        .sandboxes_tier()
        .list_tier_candidates()
        .await?;
    let default_policy = SandboxIdleTierPolicy::default();
    let now = Utc::now();
    for row in candidates {
        let spec = serde_json::from_value::<SandboxSpec>(row.spec_json.clone()).unwrap_or_default();
        match row.status.as_str() {
            "freeze_requested" => {
                let _ = freeze_sandbox(engine, &row, "api_request").await;
            }
            "snapshot_requested" => {
                let _ = snapshot_sandbox(engine, &row, "api_request").await;
            }
            "detach_requested" => {
                let _ = detach_sandbox(engine, &row, "api_request").await;
            }
            "wake_requested" => {
                let _ = ensure_sandbox_hot(engine, admission, row.sandbox_id, &spec).await;
            }
            _ => {
                let cur = SandboxTier::parse(&row.tier).unwrap_or(SandboxTier::Hot);
                let idle_secs = row
                    .last_used_at
                    .map_or(0, |t| (now - t).num_seconds().max(0) as u64);
                let policy = spec.idle_tier_policy.as_ref().unwrap_or(&default_policy);
                if let Some(next) = evaluate_idle_demotion_step(cur, idle_secs, policy) {
                    let _ = match next {
                        SandboxTier::Frozen => freeze_sandbox(engine, &row, "idle_auto_tier").await,
                        SandboxTier::Snapshot => snapshot_sandbox(engine, &row, "idle_auto_tier")
                            .await
                            .map(|_| ()),
                        SandboxTier::Detached => {
                            detach_sandbox(engine, &row, "idle_auto_tier").await
                        }
                        SandboxTier::Hot => Ok(()),
                    };
                }
            }
        }
    }
    Ok(())
}
