#![deny(warnings)]
//! 四级沙箱快照控制面 API（freeze / snapshot / wake / detach / tier-stats）。
//!
//! 严格遵守控制面/执行面隔离红线：本模块仅经 PostgreSQL 状态请求与 `NOTIFY` 唤醒 Worker，
//! 严禁依赖 `flow-engine`。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use flow_protocol::{SandboxStatus, WorkerHeadroomSnapshot};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::sandboxes::load_authorized_sandbox;

#[derive(Deserialize)]
pub struct TierStatsQuery {
    pub project_id: Option<Uuid>,
}

async fn request_tier_op(
    state: &AppState,
    auth: &AuthUser,
    id: Uuid,
    target: SandboxStatus,
    audit_action: &str,
) -> Result<Json<Value>, ApiError> {
    let existing =
        load_authorized_sandbox(state, auth, id, RbacAction::TriggerAndOperateRun).await?;
    if existing.status == "destroyed" {
        return Err(ApiError::BadRequest("该沙盒已销毁".into()));
    }
    let updated = state
        .storage
        .sandboxes()
        .request_status(id, target)
        .await?
        .ok_or_else(|| ApiError::Conflict("沙盒当前正在执行任务，无法变更分层状态".into()))?;
    let _ = state.storage.event_bus().notify_sandbox_ops().await;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            updated.project_id,
            audit_action,
            "sandbox",
            &updated.id.to_string(),
            json!({ "key": updated.key, "status": updated.status }),
        )
        .await;
    Ok(Json(json!(updated)))
}

pub async fn freeze_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    request_tier_op(
        &state,
        &auth,
        id,
        SandboxStatus::FreezeRequested,
        "sandbox.freeze_requested",
    )
    .await
}

pub async fn snapshot_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    request_tier_op(
        &state,
        &auth,
        id,
        SandboxStatus::SnapshotRequested,
        "sandbox.snapshot_requested",
    )
    .await
}

pub async fn wake_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    request_tier_op(
        &state,
        &auth,
        id,
        SandboxStatus::WakeRequested,
        "sandbox.wake_requested",
    )
    .await
}

pub async fn detach_sandbox(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    request_tier_op(
        &state,
        &auth,
        id,
        SandboxStatus::DetachRequested,
        "sandbox.detach_requested",
    )
    .await
}

fn read_control_plane_headroom(
    hot_count: u64,
    frozen_count: u64,
    snapshot_count: u64,
    detached_count: u64,
) -> WorkerHeadroomSnapshot {
    let (mut total_kb, mut avail_kb) = (0u64, 0u64);
    if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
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
    }
    let total_ram_mb = total_kb / 1024;
    let available_ram_mb = avail_kb / 1024;
    let used_ratio = if total_ram_mb == 0 {
        0.0
    } else {
        (total_ram_mb.saturating_sub(available_ram_mb) as f64) / (total_ram_mb as f64)
    };
    let zswap_available = std::fs::read_to_string("/sys/module/zswap/parameters/enabled")
        .is_ok_and(|s| s.trim().eq_ignore_ascii_case("y") || s.trim() == "1");
    let runsc_available = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|p| p.join("runsc").is_file()));
    WorkerHeadroomSnapshot {
        total_ram_mb,
        available_ram_mb,
        used_ratio,
        psi_mem_some_avg10: 0.0,
        psi_mem_full_avg10: 0.0,
        zswap_available,
        runsc_available,
        hot_count,
        frozen_count,
        snapshot_count,
        detached_count,
    }
}

/// `GET /api/v1/sandboxes/tier-stats`：返回四级沙箱数量、快照体积、平均唤醒延迟与宿主水位。
pub async fn get_tier_stats(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<TierStatsQuery>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let counts = state.storage.sandboxes_tier().counts(effective_pid).await?;
    let headroom = read_control_plane_headroom(
        counts.hot_count,
        counts.frozen_count,
        counts.snapshot_count,
        counts.detached_count,
    );
    Ok(Json(json!({
        "counts": counts,
        "headroom": headroom,
    })))
}
