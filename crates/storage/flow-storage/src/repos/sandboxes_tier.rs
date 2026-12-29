//! 四级沙箱快照元数据与层级流转统计仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 沙箱分层快照状态视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxTierStateRow {
    pub sandbox_id: Uuid,
    pub tier: String,
    pub status: String,
    pub mode: String,
    pub driver: String,
    pub container_name: Option<String>,
    pub workspace_path: Option<String>,
    pub image: Option<String>,
    pub snapshot_uri: Option<String>,
    pub snapshot_kind: Option<String>,
    pub snapshot_size_bytes: Option<i64>,
    pub snapshot_created_at: Option<DateTime<Utc>>,
    pub snapshot_meta: Value,
    pub last_wake_latency_ms: Option<i32>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub tier_changed_at: Option<DateTime<Utc>>,
    pub spec_json: Value,
}

impl SandboxTierStateRow {
    fn from_row(r: &Row) -> Self {
        Self {
            sandbox_id: r.get("id"),
            tier: r.get("tier"),
            status: r.get("status"),
            mode: r.get("mode"),
            driver: r.get("driver"),
            container_name: r.get("container_name"),
            workspace_path: r.get("workspace_path"),
            image: r.get("image"),
            snapshot_uri: r.get("snapshot_uri"),
            snapshot_kind: r.get("snapshot_kind"),
            snapshot_size_bytes: r.get("snapshot_size_bytes"),
            snapshot_created_at: r.get("snapshot_created_at"),
            snapshot_meta: r.get("snapshot_meta"),
            last_wake_latency_ms: r.get("last_wake_latency_ms"),
            last_used_at: r.get("last_used_at"),
            tier_changed_at: r.get("tier_changed_at"),
            spec_json: r.get("spec_json"),
        }
    }
}

/// 沙箱分层计数汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxTierCounts {
    pub hot_count: u64,
    pub frozen_count: u64,
    pub snapshot_count: u64,
    pub detached_count: u64,
    pub total_snapshot_bytes: u64,
    pub avg_wake_latency_ms: f64,
}

/// 更新层级与快照元数据的参数。
pub struct UpdateSandboxTierParams<'a> {
    pub sandbox_id: Uuid,
    pub tier: &'a str,
    pub status: &'a str,
    pub snapshot_uri: Option<&'a str>,
    pub snapshot_kind: Option<&'a str>,
    pub snapshot_size_bytes: Option<i64>,
    pub snapshot_meta: Option<&'a Value>,
    pub last_wake_latency_ms: Option<i32>,
    pub clear_container: bool,
    pub clear_snapshot: bool,
}

const TIER_COLS: &str = "id, tier, status, mode, driver, container_name, workspace_path, image, snapshot_uri, snapshot_kind, snapshot_size_bytes, snapshot_created_at, snapshot_meta, last_wake_latency_ms, last_used_at, tier_changed_at, spec_json";

/// 四级沙箱快照仓储。
#[derive(Clone)]
pub struct SandboxesTierRepo {
    pool: Pool,
}

impl SandboxesTierRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn get_tier_state(
        &self,
        sandbox_id: Uuid,
    ) -> Result<Option<SandboxTierStateRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {TIER_COLS} FROM sandboxes WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&sandbox_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxTierStateRow::from_row))
    }

    pub async fn set_tier_state(&self, p: UpdateSandboxTierParams<'_>) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let meta = p.snapshot_meta.cloned();
        let snap_ts = if p.snapshot_uri.is_some() {
            Some(Utc::now())
        } else {
            None
        };
        client
            .execute(
                "UPDATE sandboxes SET \
                    tier = $2, \
                    status = $3, \
                    snapshot_uri = CASE WHEN $11 THEN NULL ELSE COALESCE($4, snapshot_uri) END, \
                    snapshot_kind = CASE WHEN $11 THEN NULL ELSE COALESCE($5, snapshot_kind) END, \
                    snapshot_size_bytes = CASE WHEN $11 THEN 0 ELSE COALESCE($6, snapshot_size_bytes) END, \
                    snapshot_created_at = CASE WHEN $11 THEN NULL ELSE COALESCE($7, snapshot_created_at) END, \
                    snapshot_meta = CASE WHEN $11 THEN '{}'::jsonb ELSE COALESCE($8, snapshot_meta) END, \
                    last_wake_latency_ms = COALESCE($9, last_wake_latency_ms), \
                    container_name = CASE WHEN $10 THEN NULL ELSE container_name END, \
                    container_id = CASE WHEN $10 THEN NULL ELSE container_id END, \
                    tier_changed_at = NOW(), \
                    updated_at = NOW() \
                 WHERE id = $1",
                &[
                    &p.sandbox_id,
                    &p.tier,
                    &p.status,
                    &p.snapshot_uri,
                    &p.snapshot_kind,
                    &p.snapshot_size_bytes,
                    &snap_ts,
                    &meta,
                    &p.last_wake_latency_ms,
                    &p.clear_container,
                    &p.clear_snapshot,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 列出待处理分级请求或空闲常驻/非活跃沙箱候选。
    pub async fn list_tier_candidates(&self) -> Result<Vec<SandboxTierStateRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {TIER_COLS} FROM sandboxes \
             WHERE destroyed_at IS NULL \
               AND active_run_id IS NULL \
               AND (status IN ('freeze_requested', 'snapshot_requested', 'wake_requested', 'detach_requested') \
                    OR (mode = 'persistent' AND status IN ('ready', 'frozen', 'snapshotted'))) \
             ORDER BY last_used_at ASC NULLS FIRST \
             LIMIT 64"
        );
        let rows = client
            .query(&sql, &[])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxTierStateRow::from_row).collect())
    }

    /// 列出可被 `Wake-Makes-Room` 驱逐的闲置 `hot`/`frozen` 沙箱。
    pub async fn list_evictable(
        &self,
        exclude_id: Uuid,
    ) -> Result<Vec<SandboxTierStateRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {TIER_COLS} FROM sandboxes \
             WHERE destroyed_at IS NULL AND active_run_id IS NULL AND id <> $1 \
               AND tier IN ('hot', 'frozen') AND status IN ('ready', 'frozen', 'paused') \
             ORDER BY last_used_at ASC NULLS FIRST \
             LIMIT 32"
        );
        let rows = client
            .query(&sql, &[&exclude_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxTierStateRow::from_row).collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_tier_event(
        &self,
        sandbox_id: Uuid,
        from_tier: Option<&str>,
        to_tier: &str,
        snapshot_kind: Option<&str>,
        latency_ms: Option<i32>,
        size_bytes: Option<i64>,
        reason: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let _ = client
            .execute(
                "INSERT INTO sandbox_tier_events \
                 (id, sandbox_id, from_tier, to_tier, snapshot_kind, latency_ms, size_bytes, reason) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
                &[
                    &id,
                    &sandbox_id,
                    &from_tier,
                    &to_tier,
                    &snapshot_kind,
                    &latency_ms,
                    &size_bytes,
                    &reason,
                ],
            )
            .await;
        Ok(())
    }

    pub async fn counts(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<SandboxTierCounts, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT \
                    COUNT(*) FILTER (WHERE tier = 'hot')::bigint AS hot_cnt, \
                    COUNT(*) FILTER (WHERE tier = 'frozen')::bigint AS frozen_cnt, \
                    COUNT(*) FILTER (WHERE tier = 'snapshot')::bigint AS snap_cnt, \
                    COUNT(*) FILTER (WHERE tier = 'detached')::bigint AS det_cnt, \
                    COALESCE(SUM(snapshot_size_bytes), 0)::bigint AS snap_bytes, \
                    COALESCE(AVG(last_wake_latency_ms)::double precision, 0.0) AS avg_wake_ms \
                 FROM sandboxes \
                 WHERE destroyed_at IS NULL \
                   AND ($1::uuid IS NULL OR project_id = $1)",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SandboxTierCounts {
            hot_count: row.get::<_, i64>("hot_cnt").max(0) as u64,
            frozen_count: row.get::<_, i64>("frozen_cnt").max(0) as u64,
            snapshot_count: row.get::<_, i64>("snap_cnt").max(0) as u64,
            detached_count: row.get::<_, i64>("det_cnt").max(0) as u64,
            total_snapshot_bytes: row.get::<_, i64>("snap_bytes").max(0) as u64,
            avg_wake_latency_ms: row.get("avg_wake_ms"),
        })
    }
}
