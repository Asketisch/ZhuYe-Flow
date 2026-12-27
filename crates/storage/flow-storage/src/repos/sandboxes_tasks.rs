//! 沙盒后台任务认领、租约回收与运行态持久化（从 `sandboxes.rs` 拆分以控制单文件长度）。

use flow_protocol::SandboxStatus;
use uuid::Uuid;

use super::sandboxes::{SBX_COLS, SBX_COLS_S, SandboxRow, SandboxesRepo};
use crate::StorageError;

impl SandboxesRepo {
    /// 列出所有尚未处置的沙盒运维任务、已终态 Run 遗留的即用即销毁沙盒，以及租约已过期的 `busy` 僵尸沙盒。
    pub async fn list_pending_worker_tasks(&self) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            SELECT {SBX_COLS_S} FROM sandboxes s
            LEFT JOIN runs r ON r.id = s.bound_run_id
            WHERE (
                s.mode = 'persistent'
                AND (
                    s.status IN ('provisioning', 'stop_requested', 'reset_requested', 'destroy_requested')
                    OR (s.status = 'busy' AND s.lease_until IS NOT NULL AND s.lease_until < NOW())
                )
            ) OR (
                s.mode = 'ephemeral'
                AND s.status <> 'destroyed'
                AND (
                    s.status = 'destroy_requested'
                    OR (s.status = 'busy' AND s.lease_until IS NOT NULL AND s.lease_until < NOW())
                    OR r.id IS NULL
                    OR r.status IN ('succeeded', 'cancelled')
                )
            )
            ORDER BY s.updated_at ASC
            LIMIT 100
            "#
        );
        let rows = client
            .query(&sql, &[])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxRow::from_row).collect())
    }

    /// 原子认领常驻沙盒的互斥执行权（支持租约超时接管，防止 Worker 崩溃锁死）。
    pub async fn acquire_persistent(
        &self,
        sandbox_id: Uuid,
        run_id: Uuid,
        worker_id: &str,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE sandboxes
            SET status = 'busy',
                active_run_id = $2,
                worker_id = $3,
                lease_until = NOW() + INTERVAL '5 minutes',
                last_used_at = NOW(),
                last_error = NULL,
                updated_at = NOW()
            WHERE id = $1
              AND mode = 'persistent'
              AND (
                  status IN ('ready', 'stopped', 'paused', 'provisioning', 'error')
                  OR active_run_id = $2
                  OR (status = 'busy' AND lease_until IS NOT NULL AND lease_until < NOW())
              )
            RETURNING {SBX_COLS}
            "#
        );
        let row = client
            .query_opt(&sql, &[&sandbox_id, &run_id, &worker_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    pub async fn release_persistent(
        &self,
        sandbox_id: Uuid,
        run_id: Uuid,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE sandboxes
                SET status = CASE WHEN status = 'busy' THEN 'ready' ELSE status END,
                    active_run_id = NULL,
                    lease_until = NULL,
                    last_used_at = NOW(),
                    updated_at = NOW()
                WHERE id = $1 AND active_run_id = $2
                "#,
                &[&sandbox_id, &run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_runtime_state(
        &self,
        sandbox_id: Uuid,
        status: SandboxStatus,
        driver: Option<&str>,
        workspace_path: Option<&str>,
        container_name: Option<&str>,
        container_id: Option<&str>,
        active_run_id: Option<Uuid>,
        worker_id: Option<&str>,
        last_error: Option<&str>,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let status_str = status.as_str();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        // 围栏保护：当沙盒处于未过期 busy 且已被其他 Worker 持有时，阻止旧 Worker 覆盖运行态。
        let sql = format!(
            r#"
            UPDATE sandboxes
            SET status = $2,
                driver = COALESCE($3, driver),
                workspace_path = COALESCE($4, workspace_path),
                container_name = COALESCE($5, container_name),
                container_id = COALESCE($6, container_id),
                active_run_id = $7,
                worker_id = COALESCE($8, worker_id),
                lease_until = CASE WHEN $2 = 'busy' THEN NOW() + INTERVAL '5 minutes' ELSE NULL END,
                last_error = $9,
                last_used_at = NOW(),
                updated_at = NOW()
            WHERE id = $1
              AND (
                  status <> 'busy'
                  OR worker_id IS NULL
                  OR $8::text IS NULL
                  OR worker_id = $8
                  OR (lease_until IS NOT NULL AND lease_until < NOW())
              )
            RETURNING {SBX_COLS}
            "#
        );
        let row = client
            .query_opt(
                &sql,
                &[
                    &sandbox_id,
                    &status_str,
                    &driver,
                    &workspace_path,
                    &container_name,
                    &container_id,
                    &active_run_id,
                    &worker_id,
                    &last_error,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    pub async fn request_status(
        &self,
        sandbox_id: Uuid,
        target: SandboxStatus,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let target_str = target.as_str();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE sandboxes SET status = $2, last_error = NULL, updated_at = NOW() \
             WHERE id = $1 AND status <> 'destroyed' AND (status <> 'busy' OR $2 = 'destroy_requested') \
             RETURNING {SBX_COLS}"
        );
        let row = client
            .query_opt(&sql, &[&sandbox_id, &target_str])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    /// 原子认领后台运维操作（写入租约截止时间，并允许接管租约已过期的 `busy` 状态防止 Worker 崩溃锁死）。
    pub async fn claim_maintenance(
        &self,
        sandbox_id: Uuid,
        expected_status: &str,
        worker_id: &str,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE sandboxes SET status = 'busy', worker_id = $3, lease_until = NOW() + INTERVAL '5 minutes', updated_at = NOW() \
             WHERE id = $1 AND (status = $2 OR (status = 'busy' AND lease_until IS NOT NULL AND lease_until < NOW())) \
             RETURNING {SBX_COLS}"
        );
        let row = client
            .query_opt(&sql, &[&sandbox_id, &expected_status, &worker_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    pub async fn mark_destroyed(&self, sandbox_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE sandboxes SET status = 'destroyed', active_run_id = NULL, container_id = NULL, lease_until = NULL, \
                 destroyed_at = COALESCE(destroyed_at, NOW()), updated_at = NOW() WHERE id = $1",
                &[&sandbox_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
