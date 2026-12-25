//! `SandboxesRepo` 扩展方法：配置更新、运行时快照、资源采样、空闲停止与控制台动作。

use chrono::{DateTime, Utc};
use flow_protocol::{SandboxRuntimeSnapshot, SandboxSpec, SandboxStatsSample, SandboxStatus};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::sandboxes::{SBX_COLS, SandboxRow, SandboxesRepo};
use crate::StorageError;

/// 沙箱扩展运行时元数据（对应迁移 014 新增列）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxRuntimeMeta {
    pub id: Uuid,
    pub profile_id: Option<Uuid>,
    pub spec_hash: Option<String>,
    pub runtime_snapshot: Option<serde_json::Value>,
    pub last_stats: Option<serde_json::Value>,
    pub health_status: String,
    pub idle_ttl_secs: Option<i32>,
    pub auto_stop_at: Option<DateTime<Utc>>,
    pub last_probe_at: Option<DateTime<Utc>>,
}

impl SandboxRuntimeMeta {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            profile_id: r.get("profile_id"),
            spec_hash: r.get("spec_hash"),
            runtime_snapshot: r.get("runtime_snapshot"),
            last_stats: r.get("last_stats"),
            health_status: r.get("health_status"),
            idle_ttl_secs: r.get("idle_ttl_secs"),
            auto_stop_at: r.get("auto_stop_at"),
            last_probe_at: r.get("last_probe_at"),
        }
    }
}

impl SandboxesRepo {
    /// 获取单个沙箱的扩展运行时元数据。
    pub async fn get_runtime_meta(
        &self,
        sandbox_id: Uuid,
    ) -> Result<Option<SandboxRuntimeMeta>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, profile_id, spec_hash, runtime_snapshot, last_stats, health_status, idle_ttl_secs, auto_stop_at, last_probe_at \
                 FROM sandboxes WHERE id = $1",
                &[&sandbox_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRuntimeMeta::from_row))
    }

    /// 批量获取多个沙箱的扩展运行时元数据。
    pub async fn list_runtime_meta(
        &self,
        ids: &[Uuid],
    ) -> Result<std::collections::BTreeMap<Uuid, SandboxRuntimeMeta>, StorageError> {
        if ids.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, profile_id, spec_hash, runtime_snapshot, last_stats, health_status, idle_ttl_secs, auto_stop_at, last_probe_at \
                 FROM sandboxes WHERE id = ANY($1)",
                &[&ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut map = std::collections::BTreeMap::new();
        for r in rows {
            let meta = SandboxRuntimeMeta::from_row(&r);
            map.insert(meta.id, meta);
        }
        Ok(map)
    }

    /// 更新沙箱期望配置（`PATCH /sandboxes/{id}`），记录新的 `spec_hash` 与可选 `profile_id`/`idle_ttl_secs`。
    pub async fn update_spec(
        &self,
        sandbox_id: Uuid,
        name: Option<&str>,
        spec: &SandboxSpec,
        spec_hash: &str,
        profile_id: Option<Uuid>,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let idle_ttl = spec.idle_ttl_secs.map(|v| v.min(i32::MAX as u64) as i32);
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE sandboxes SET \
                name = COALESCE($2, name), \
                driver = CASE WHEN $3 = '' THEN driver ELSE $3 END, \
                image = $4, \
                spec_json = $5, \
                spec_hash = $6, \
                profile_id = COALESCE($7, profile_id), \
                idle_ttl_secs = $8, \
                updated_at = NOW() \
             WHERE id = $1 AND status <> 'destroyed' RETURNING {SBX_COLS}"
        );
        let row = client
            .query_opt(
                &sql,
                &[
                    &sandbox_id,
                    &name,
                    &spec.driver,
                    &spec.image,
                    &spec_json,
                    &spec_hash,
                    &profile_id,
                    &idle_ttl,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    /// 更新容器运行时 Inspect 脱敏快照与健康状态。
    pub async fn update_runtime_snapshot(
        &self,
        sandbox_id: Uuid,
        snapshot: &SandboxRuntimeSnapshot,
        spec_hash: Option<&str>,
    ) -> Result<(), StorageError> {
        let snap_json =
            serde_json::to_value(snapshot).map_err(|e| StorageError::Backend(e.to_string()))?;
        let health = snapshot.health_status.as_deref().unwrap_or("unknown");
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE sandboxes SET runtime_snapshot = $2, health_status = $3, \
                 spec_hash = COALESCE($4, spec_hash), last_probe_at = NOW(), updated_at = NOW() \
                 WHERE id = $1",
                &[&sandbox_id, &snap_json, &health, &spec_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 更新容器最新资源监控采样点。
    pub async fn update_stats(
        &self,
        sandbox_id: Uuid,
        stats: &SandboxStatsSample,
    ) -> Result<(), StorageError> {
        let json = serde_json::to_value(stats).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE sandboxes SET last_stats = $2, last_probe_at = NOW() WHERE id = $1",
                &[&sandbox_id, &json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 列出扩展控制状态（含暂停/恢复/重启/重建）下待处理的运维任务。
    pub async fn list_pending_extended_tasks(&self) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {SBX_COLS} FROM sandboxes \
             WHERE mode = 'persistent' AND status IN ( \
                 'provisioning', 'stop_requested', 'pause_requested', 'unpause_requested', \
                 'restart_requested', 'reset_requested', 'recreate_requested', 'destroy_requested' \
             ) ORDER BY updated_at ASC LIMIT 100"
        );
        let rows = client
            .query(&sql, &[])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxRow::from_row).collect())
    }

    /// 列出已超过 `idle_ttl_secs` 空闲阈值的常驻沙箱（供 Worker 自动停止）。
    pub async fn list_idle_for_autostop(&self) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {SBX_COLS} FROM sandboxes \
             WHERE mode = 'persistent' AND status = 'ready' \
               AND idle_ttl_secs IS NOT NULL AND idle_ttl_secs > 0 \
               AND last_used_at IS NOT NULL \
               AND last_used_at + make_interval(secs => idle_ttl_secs) < NOW() \
             LIMIT 50"
        );
        let rows = client
            .query(&sql, &[])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxRow::from_row).collect())
    }

    /// 列出符合 GC 回收条件的已终态临时沙箱或过期错误沙箱。
    pub async fn list_gc_candidates(
        &self,
        failed_ttl_hours: i32,
    ) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT s.* FROM sandboxes s
                LEFT JOIN runs r ON r.id = s.bound_run_id
                WHERE s.mode = 'ephemeral' AND s.status <> 'destroyed' AND (
                    r.id IS NULL
                    OR r.status IN ('succeeded', 'cancelled')
                    OR (r.status = 'failed' AND s.updated_at < NOW() - make_interval(hours => $1))
                )
                ORDER BY s.updated_at ASC LIMIT 200
                "#,
                &[&failed_ttl_hours.max(1)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxRow::from_row).collect())
    }

    /// 允许对 paused 状态执行 unpause/stop/destroy，对 busy 仅允许 destroy。
    pub async fn request_extended_status(
        &self,
        sandbox_id: Uuid,
        target: SandboxStatus,
    ) -> Result<Option<SandboxRow>, StorageError> {
        self.request_status(sandbox_id, target).await
    }

    /// 查询对指定项目可见的全部常驻沙盒键名（同时包含项目级与 `project_id IS NULL` 全局常驻沙盒）。
    pub async fn list_visible_persistent_keys(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<std::collections::BTreeSet<String>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT key FROM sandboxes WHERE mode = 'persistent' AND status <> 'destroyed' \
                 AND (project_id IS NULL OR project_id = $1)",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| r.get::<_, String>("key"))
            .collect())
    }

    /// 回收已过期租约且绑定 Run 不再运行中的常驻沙盒，将其从 `busy` 恢复为 `ready`。
    pub async fn reclaim_expired_busy_sandboxes(&self) -> Result<u64, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                UPDATE sandboxes s
                SET status = 'ready',
                    active_run_id = NULL,
                    lease_until = NULL,
                    updated_at = NOW()
                WHERE s.mode = 'persistent'
                  AND s.status = 'busy'
                  AND s.lease_until IS NOT NULL
                  AND s.lease_until < NOW()
                  AND NOT EXISTS (
                      SELECT 1 FROM runs r
                      WHERE r.id = s.active_run_id AND r.status = 'running'
                        AND r.lease_until IS NOT NULL AND r.lease_until >= NOW()
                  )
                "#,
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n)
    }
}
