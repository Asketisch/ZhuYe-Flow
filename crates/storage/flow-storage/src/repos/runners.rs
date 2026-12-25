//! 远程执行机（Runners）绑定码、节点注册心跳与下发任务队列仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Runner 一次性绑定码行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerBindCodeRow {
    pub id: Uuid,
    pub code_prefix: String,
    pub owner_user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub label: String,
    pub expires_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// 远程执行机节点行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerRow {
    pub id: Uuid,
    pub name: String,
    pub hostname: String,
    pub os_arch: String,
    pub owner_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub shared_project_ids: serde_json::Value,
    pub is_cloud_pool: bool,
    pub status: String,
    pub run_limit: i32,
    pub active_runs: i32,
    pub allow_privileged_sandbox: bool,
    pub capabilities_json: serde_json::Value,
    pub runtimes_json: serde_json::Value,
    pub labels_json: serde_json::Value,
    pub last_heartbeat_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RunnerRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            name: r.get("name"),
            hostname: r.get("hostname"),
            os_arch: r.get("os_arch"),
            owner_user_id: r.get("owner_user_id"),
            project_id: r.get("project_id"),
            shared_project_ids: r.get("shared_project_ids"),
            is_cloud_pool: r.get("is_cloud_pool"),
            status: r.get("status"),
            run_limit: r.get("run_limit"),
            active_runs: r.get("active_runs"),
            allow_privileged_sandbox: r.get("allow_privileged_sandbox"),
            capabilities_json: r.get("capabilities_json"),
            runtimes_json: r.get("runtimes_json"),
            labels_json: r.get("labels_json"),
            last_heartbeat_at: r.get("last_heartbeat_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// Runner 控制任务行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerTaskRow {
    pub id: Uuid,
    pub runner_id: Uuid,
    pub run_id: Option<Uuid>,
    pub action: String,
    pub payload: serde_json::Value,
    pub status: String,
    pub result: serde_json::Value,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RunnerTaskRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            runner_id: r.get("runner_id"),
            run_id: r.get("run_id"),
            action: r.get("action"),
            payload: r.get("payload"),
            status: r.get("status"),
            result: r.get("result"),
            error: r.get("error"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 远程执行机平面仓储。
#[derive(Clone)]
pub struct RunnersRepo {
    pool: Pool,
}

impl RunnersRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create_bind_code(
        &self,
        code_hash: &str,
        code_prefix: &str,
        owner_user_id: Uuid,
        project_id: Option<Uuid>,
        label: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<RunnerBindCodeRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO runner_bind_codes (id, code_hash, code_prefix, owner_user_id, project_id, label, expires_at)
                VALUES ($1,$2,$3,$4,$5,$6,$7)
                RETURNING id, code_prefix, owner_user_id, project_id, label, expires_at, used_at, created_at
                "#,
                &[&id, &code_hash, &code_prefix, &owner_user_id, &project_id, &label, &expires_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunnerBindCodeRow {
            id: r.get("id"),
            code_prefix: r.get("code_prefix"),
            owner_user_id: r.get("owner_user_id"),
            project_id: r.get("project_id"),
            label: r.get("label"),
            expires_at: r.get("expires_at"),
            used_at: r.get("used_at"),
            created_at: r.get("created_at"),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn register_with_bind_code(
        &self,
        code_hash: &str,
        name: &str,
        hostname: &str,
        os_arch: &str,
        token_hash: &str,
        runtimes_json: serde_json::Value,
        capabilities_json: serde_json::Value,
    ) -> Result<Option<RunnerRow>, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let code_row = tx
            .query_opt(
                r#"
                UPDATE runner_bind_codes
                SET used_at = NOW()
                WHERE code_hash = $1 AND used_at IS NULL AND expires_at > NOW()
                RETURNING owner_user_id, project_id
                "#,
                &[&code_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(c) = code_row else {
            return Ok(None);
        };
        let owner_user_id: Uuid = c.get("owner_user_id");
        let project_id: Option<Uuid> = c.get("project_id");
        let id = Uuid::new_v4();
        let r = tx
            .query_one(
                r#"
                INSERT INTO runners (
                    id, name, hostname, os_arch, owner_user_id, project_id,
                    token_hash, runtimes_json, capabilities_json
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
                RETURNING *
                "#,
                &[
                    &id,
                    &name,
                    &hostname,
                    &os_arch,
                    &owner_user_id,
                    &project_id,
                    &token_hash,
                    &runtimes_json,
                    &capabilities_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(Some(RunnerRow::from_row(&r)))
    }

    pub async fn find_by_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<RunnerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT * FROM runners WHERE token_hash = $1",
                &[&token_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunnerRow::from_row))
    }

    pub async fn heartbeat(
        &self,
        runner_id: Uuid,
        active_runs: i32,
        runtimes_json: Option<serde_json::Value>,
    ) -> Result<Option<RunnerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE runners
                SET status = CASE WHEN status IN ('disabled', 'draining') THEN status ELSE 'online' END,
                    active_runs = $2,
                    runtimes_json = COALESCE($3, runtimes_json),
                    last_heartbeat_at = NOW(),
                    updated_at = NOW()
                WHERE id = $1
                RETURNING *
                "#,
                &[&runner_id, &active_runs, &runtimes_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunnerRow::from_row))
    }

    pub async fn list_runners(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<RunnerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM runners
                WHERE ($1::uuid IS NULL OR project_id = $1 OR is_cloud_pool = TRUE OR shared_project_ids ? $1::text)
                ORDER BY created_at DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunnerRow::from_row).collect())
    }

    /// 按用户身份作用域列出可见执行机：非管理员未传项目时仅返回本人所属项目、云池与共享 Runner。
    pub async fn list_runners_for_user(
        &self,
        user_id: Uuid,
        is_admin: bool,
        project_id: Option<Uuid>,
    ) -> Result<Vec<RunnerRow>, StorageError> {
        if is_admin || project_id.is_some() {
            return self.list_runners(project_id).await;
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT DISTINCT r.* FROM runners r
                LEFT JOIN project_members pm ON pm.project_id = r.project_id AND pm.user_id = $1
                WHERE r.is_cloud_pool = TRUE
                   OR pm.user_id IS NOT NULL
                   OR EXISTS (
                       SELECT 1 FROM project_members pm2
                       WHERE pm2.user_id = $1 AND r.shared_project_ids ? pm2.project_id::text
                   )
                ORDER BY r.created_at DESC
                "#,
                &[&user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunnerRow::from_row).collect())
    }

    pub async fn update_runner_settings(
        &self,
        id: Uuid,
        name: Option<&str>,
        run_limit: Option<i32>,
        allow_privileged_sandbox: Option<bool>,
        status: Option<&str>,
    ) -> Result<Option<RunnerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE runners
                SET name = COALESCE($2, name),
                    run_limit = COALESCE($3, run_limit),
                    allow_privileged_sandbox = COALESCE($4, allow_privileged_sandbox),
                    status = COALESCE($5, status),
                    updated_at = NOW()
                WHERE id = $1
                RETURNING *
                "#,
                &[&id, &name, &run_limit, &allow_privileged_sandbox, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunnerRow::from_row))
    }

    pub async fn delete_runner(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM runners WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn enqueue_task(
        &self,
        runner_id: Uuid,
        run_id: Option<Uuid>,
        action: &str,
        payload: serde_json::Value,
    ) -> Result<RunnerTaskRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                "INSERT INTO runner_tasks (id, runner_id, run_id, action, payload) VALUES ($1,$2,$3,$4,$5) RETURNING *",
                &[&id, &runner_id, &run_id, &action, &payload],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunnerTaskRow::from_row(&r))
    }

    pub async fn poll_next_task(
        &self,
        runner_id: Uuid,
    ) -> Result<Option<RunnerTaskRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE runner_tasks
                SET status = 'running', lease_until = NOW() + INTERVAL '5 minutes', updated_at = NOW()
                WHERE id = (
                    SELECT id FROM runner_tasks
                    WHERE runner_id = $1
                      AND (status = 'queued' OR (status = 'running' AND lease_until IS NOT NULL AND lease_until < NOW()))
                    ORDER BY created_at ASC
                    FOR UPDATE SKIP LOCKED
                    LIMIT 1
                )
                RETURNING *
                "#,
                &[&runner_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunnerTaskRow::from_row))
    }

    pub async fn complete_task(
        &self,
        task_id: Uuid,
        runner_id: Uuid,
        succeeded: bool,
        result: serde_json::Value,
        error: Option<&str>,
    ) -> Result<Option<RunnerTaskRow>, StorageError> {
        let status = if succeeded { "succeeded" } else { "failed" };
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE runner_tasks
                SET status = $3, result = $4, error = $5, lease_until = NULL, updated_at = NOW()
                WHERE id = $1 AND runner_id = $2
                RETURNING *
                "#,
                &[&task_id, &runner_id, &status, &result, &error],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunnerTaskRow::from_row))
    }

    pub async fn list_tasks(&self, runner_id: Uuid) -> Result<Vec<RunnerTaskRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM runner_tasks WHERE runner_id = $1 ORDER BY created_at DESC LIMIT 50",
                &[&runner_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunnerTaskRow::from_row).collect())
    }

    /// 统计该 Runner 当前待领取的排队任务数。
    ///
    /// 心跳响应携带该提示（对标即时派发语义）：Runner 得知有待领任务后可立即
    /// 拉取，而不必等待下一个轮询周期。
    pub async fn pending_task_hint(&self, runner_id: Uuid) -> Result<i64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::bigint FROM runner_tasks WHERE runner_id = $1 AND status = 'queued'",
                &[&runner_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.get(0))
    }
}
