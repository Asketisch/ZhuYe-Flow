//! 常驻沙盒与即用即销毁沙盒环境仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{SandboxMode, SandboxSpec, SandboxStatus};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
use crate::StorageError;

/// 沙盒环境持久化行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub mode: String,
    pub driver: String,
    pub status: String,
    pub image: Option<String>,
    pub workspace_path: Option<String>,
    pub container_name: Option<String>,
    pub container_id: Option<String>,
    pub source_sandbox_id: Option<Uuid>,
    pub bound_run_id: Option<Uuid>,
    pub active_run_id: Option<Uuid>,
    pub worker_id: Option<String>,
    pub spec_json: serde_json::Value,
    pub last_error: Option<String>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub destroyed_at: Option<DateTime<Utc>>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub(crate) const SBX_COLS: &str = "id, project_id, key, name, mode, driver, status, image, workspace_path, container_name, container_id, source_sandbox_id, bound_run_id, active_run_id, worker_id, spec_json, last_error, last_used_at, destroyed_at, created_by, created_at, updated_at";

impl SandboxRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            mode: r.get("mode"),
            driver: r.get("driver"),
            status: r.get("status"),
            image: r.get("image"),
            workspace_path: r.get("workspace_path"),
            container_name: r.get("container_name"),
            container_id: r.get("container_id"),
            source_sandbox_id: r.get("source_sandbox_id"),
            bound_run_id: r.get("bound_run_id"),
            active_run_id: r.get("active_run_id"),
            worker_id: r.get("worker_id"),
            spec_json: r.get("spec_json"),
            last_error: r.get("last_error"),
            last_used_at: r.get("last_used_at"),
            destroyed_at: r.get("destroyed_at"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 创建沙盒记录参数。
#[derive(Debug, Clone)]
pub struct NewSandboxParams {
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub mode: SandboxMode,
    pub driver: String,
    pub image: Option<String>,
    pub workspace_path: Option<String>,
    pub container_name: Option<String>,
    pub source_sandbox_id: Option<Uuid>,
    pub bound_run_id: Option<Uuid>,
    pub spec: SandboxSpec,
    pub created_by: Option<Uuid>,
}

/// 沙盒仓储。
#[derive(Clone)]
pub struct SandboxesRepo {
    pool: Pool,
}

impl SandboxesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    pub async fn create_sandbox(&self, p: NewSandboxParams) -> Result<SandboxRow, StorageError> {
        let id = Uuid::new_v4();
        let mode_str = p.mode.as_str();
        let driver = if p.driver.trim().is_empty() {
            "auto".to_string()
        } else {
            p.driver.trim().to_string()
        };
        let spec_json =
            serde_json::to_value(&p.spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            INSERT INTO sandboxes (
                id, project_id, key, name, mode, driver, status, image, workspace_path,
                container_name, source_sandbox_id, bound_run_id, spec_json, created_by
            ) VALUES ($1, $2, $3, $4, $5, $6, 'provisioning', $7, $8, $9, $10, $11, $12, $13)
            RETURNING {SBX_COLS}
            "#
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &p.project_id,
                    &p.key,
                    &p.name,
                    &mode_str,
                    &driver,
                    &p.image,
                    &p.workspace_path,
                    &p.container_name,
                    &p.source_sandbox_id,
                    &p.bound_run_id,
                    &spec_json,
                    &p.created_by,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(SandboxRow::from_row(&row))
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {SBX_COLS} FROM sandboxes WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    pub async fn get_persistent_by_key(
        &self,
        project_id: Option<Uuid>,
        key: &str,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            SELECT {SBX_COLS} FROM sandboxes
            WHERE mode = 'persistent' AND status <> 'destroyed' AND key = $2
              AND (project_id = $1 OR project_id IS NULL)
            ORDER BY CASE WHEN project_id = $1 THEN 0 ELSE 1 END
            LIMIT 1
            "#
        );
        let row = client
            .query_opt(&sql, &[&project_id, &key])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    /// 幂等获取或创建常驻沙盒记录（防止多并发 Run 同时自动初始化时重复建表）。
    pub async fn ensure_persistent(&self, p: NewSandboxParams) -> Result<SandboxRow, StorageError> {
        if let Some(existing) = self.get_persistent_by_key(p.project_id, &p.key).await? {
            return Ok(existing);
        }
        match self.create_sandbox(p.clone()).await {
            Ok(row) => Ok(row),
            Err(StorageError::Conflict(_)) => self
                .get_persistent_by_key(p.project_id, &p.key)
                .await?
                .ok_or_else(|| StorageError::Backend("常驻沙盒并发初始化后查询失败".to_string())),
            Err(e) => Err(e),
        }
    }

    pub async fn get_ephemeral_for_run(
        &self,
        run_id: Uuid,
    ) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {SBX_COLS} FROM sandboxes WHERE mode = 'ephemeral' AND bound_run_id = $1 AND status <> 'destroyed' LIMIT 1"
        );
        let row = client
            .query_opt(&sql, &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    /// 查询指定 Run 关联的沙盒信息（包括已销毁记录，供监控视图追溯）。
    pub async fn get_for_run(&self, run_id: Uuid) -> Result<Option<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT s.* FROM sandboxes s
                LEFT JOIN runs r ON r.sandbox_id = s.id
                WHERE r.id = $1 OR s.bound_run_id = $1
                ORDER BY CASE WHEN r.id = $1 THEN 0 ELSE 1 END, s.created_at DESC
                LIMIT 1
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxRow::from_row))
    }

    pub async fn list_for_project(
        &self,
        project_id: Option<Uuid>,
        mode_filter: Option<&str>,
        include_destroyed: bool,
        limit: i64,
    ) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            SELECT {SBX_COLS} FROM sandboxes
            WHERE ($1::uuid IS NULL OR project_id = $1)
              AND ($2::text IS NULL OR mode = $2)
              AND ($3::boolean OR status <> 'destroyed')
            ORDER BY CASE WHEN mode = 'persistent' THEN 0 ELSE 1 END, created_at DESC
            LIMIT $4
            "#
        );
        let rows = client
            .query(
                &sql,
                &[&project_id, &mode_filter, &include_destroyed, &limit],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxRow::from_row).collect())
    }

    /// 列出所有尚未处置的沙盒运维任务或已终态 Run 遗留的即用即销毁沙盒。
    pub async fn list_pending_worker_tasks(&self) -> Result<Vec<SandboxRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT s.* FROM sandboxes s
                LEFT JOIN runs r ON r.id = s.bound_run_id
                WHERE (
                    s.mode = 'persistent'
                    AND s.status IN ('provisioning', 'stop_requested', 'reset_requested', 'destroy_requested')
                ) OR (
                    s.mode = 'ephemeral'
                    AND s.status <> 'destroyed'
                    AND (
                        s.status = 'destroy_requested'
                        OR r.id IS NULL
                        OR r.status IN ('succeeded', 'cancelled')
                    )
                )
                ORDER BY s.updated_at ASC
                LIMIT 100
                "#,
                &[],
            )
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

    /// 原子认领后台运维操作（写入租约截止时间，避免运维途中 Worker 崩溃导致永久卡在 busy）。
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
             WHERE id = $1 AND status = $2 RETURNING {SBX_COLS}"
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
                "UPDATE sandboxes SET status = 'destroyed', active_run_id = NULL, container_id = NULL, \
                 destroyed_at = COALESCE(destroyed_at, NOW()), updated_at = NOW() WHERE id = $1",
                &[&sandbox_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
