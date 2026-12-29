//! Run 调度与分布式 Lease 认领仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{PauseMode, RunStatus};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Run 主表行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub workflow_id: Uuid,
    pub workflow_revision: i32,
    pub parent_run_id: Option<Uuid>,
    pub triggered_by: Option<Uuid>,
    pub sandbox_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub work_branch: Option<String>,
    pub git_commit_sha: Option<String>,
    pub issue_id: Option<Uuid>,
    pub status: String,
    pub workflow_snapshot: serde_json::Value,
    pub inputs: serde_json::Value,
    pub variables: serde_json::Value,
    pub owner_worker_id: Option<String>,
    pub lease_until: Option<DateTime<Utc>>,
    pub execution_generation: i32,
    pub pause_requested: bool,
    pub cancel_requested: bool,
    pub pause_mode: String,
    pub runtime_breakpoints: serde_json::Value,
    pub pending_jump: Option<serde_json::Value>,
    pub sandbox_overrides: Option<serde_json::Value>,
    pub taken_over_by: Option<Uuid>,
    pub usage_totals: serde_json::Value,
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RunRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            workflow_id: r.get("workflow_id"),
            workflow_revision: r.get("workflow_revision"),
            parent_run_id: r.get("parent_run_id"),
            triggered_by: r.get("triggered_by"),
            sandbox_id: r.get("sandbox_id"),
            repository_id: r.get("repository_id"),
            base_branch: r.get("base_branch"),
            work_branch: r.get("work_branch"),
            git_commit_sha: r.get("git_commit_sha"),
            issue_id: r.get("issue_id"),
            status: r.get("status"),
            workflow_snapshot: r.get("workflow_snapshot"),
            inputs: r.get("inputs"),
            variables: r.get("variables"),
            owner_worker_id: r.get("owner_worker_id"),
            lease_until: r.get("lease_until"),
            execution_generation: r.get("execution_generation"),
            pause_requested: r.get("pause_requested"),
            cancel_requested: r.get("cancel_requested"),
            pause_mode: r.get("pause_mode"),
            runtime_breakpoints: r.get("runtime_breakpoints"),
            pending_jump: r.get("pending_jump"),
            sandbox_overrides: r.get("sandbox_overrides"),
            taken_over_by: r.get("taken_over_by"),
            usage_totals: r.get("usage_totals"),
            error: r.get("error"),
            started_at: r.get("started_at"),
            finished_at: r.get("finished_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

pub(crate) const RUN_COLS: &str = "id, project_id, workflow_id, workflow_revision, parent_run_id, triggered_by, sandbox_id, repository_id, base_branch, work_branch, git_commit_sha, issue_id, status, workflow_snapshot, inputs, variables, owner_worker_id, lease_until, execution_generation, pause_requested, cancel_requested, pause_mode, runtime_breakpoints, pending_jump, sandbox_overrides, taken_over_by, usage_totals, error, started_at, finished_at, created_at, updated_at";

/// Run 调度与节点执行状态仓储。
#[derive(Clone)]
pub struct RunsRepo {
    pool: Pool,
}

impl RunsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_run(
        &self,
        project_id: Option<Uuid>,
        workflow_id: Uuid,
        workflow_revision: i32,
        parent_run_id: Option<Uuid>,
        triggered_by: Option<Uuid>,
        snapshot: serde_json::Value,
        inputs: serde_json::Value,
        variables: serde_json::Value,
    ) -> Result<RunRow, StorageError> {
        let id = Uuid::new_v4();
        let sql = format!(
            "INSERT INTO runs (id, project_id, workflow_id, workflow_revision, parent_run_id, triggered_by, status, workflow_snapshot, inputs, variables) VALUES ($1, $2, $3, $4, $5, $6, 'queued', $7, $8, $9) RETURNING {RUN_COLS}"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &project_id,
                    &workflow_id,
                    &workflow_revision,
                    &parent_run_id,
                    &triggered_by,
                    &snapshot,
                    &inputs,
                    &variables,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunRow::from_row(&row))
    }

    pub async fn get_by_id(&self, run_id: Uuid) -> Result<Option<RunRow>, StorageError> {
        let sql = format!("SELECT {RUN_COLS} FROM runs WHERE id = $1");
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(&sql, &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunRow::from_row))
    }

    pub async fn list_for_project(
        &self,
        project_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<RunRow>, StorageError> {
        let sql = format!(
            "SELECT {RUN_COLS} FROM runs WHERE ($1::uuid IS NULL OR project_id = $1) ORDER BY created_at DESC LIMIT $2"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(&sql, &[&project_id, &limit.clamp(1, 200)])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunRow::from_row).collect())
    }

    /// 按多个项目 ID 一次性查询最新运行记录（消除仪表盘列表 N+1 查询）。
    pub async fn list_for_projects(
        &self,
        project_ids: &[Uuid],
        limit: i64,
    ) -> Result<Vec<RunRow>, StorageError> {
        if project_ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {RUN_COLS} FROM runs WHERE project_id = ANY($1) ORDER BY created_at DESC LIMIT $2"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(&sql, &[&project_ids, &limit.clamp(1, 200)])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunRow::from_row).collect())
    }

    /// 原子认领一个可调度或租约过期的 Run（防并发重复认领与脑裂）。
    pub async fn claim_next_run(
        &self,
        worker_id: &str,
        lease_secs: i64,
    ) -> Result<Option<RunRow>, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        // queued 状态下忽略待暂停任务；若 running 状态租约已过期则允许接管以便立即落盘为 paused，
        // 同时跳过显式定向到私有 Runner 的任务，避免云端 Worker 抢跑。
        let candidate = tx
            .query_opt(
                r#"
                SELECT id FROM runs
                WHERE (
                    (status = 'queued' AND pause_requested = FALSE)
                    OR (status = 'running' AND (lease_until IS NULL OR lease_until < NOW()))
                )
                  AND target_runner_id IS NULL
                  AND execution_pool <> 'local_runner'
                ORDER BY created_at ASC
                LIMIT 1
                FOR UPDATE SKIP LOCKED
                "#,
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let Some(cand_row) = candidate else {
            tx.rollback().await.ok();
            return Ok(None);
        };
        let run_id: Uuid = cand_row.get(0);
        let secs = lease_secs as f64;

        let sql = format!(
            r#"
            UPDATE runs
            SET status = 'running',
                owner_worker_id = $2,
                lease_until = NOW() + make_interval(secs => $3::double precision),
                execution_generation = execution_generation + 1,
                started_at = COALESCE(started_at, NOW()),
                updated_at = NOW()
            WHERE id = $1
            RETURNING {RUN_COLS}
            "#
        );
        let row = tx
            .query_one(&sql, &[&run_id, &worker_id, &secs])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(Some(RunRow::from_row(&row)))
    }

    /// 精确认领指定 Run（供 `SubFlow` 子工作流内联调度复用 Lease 语义）。
    pub async fn claim_specific_run(
        &self,
        run_id: Uuid,
        worker_id: &str,
        lease_secs: i64,
    ) -> Result<Option<RunRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let secs = lease_secs as f64;
        let sql = format!(
            r#"
            UPDATE runs
            SET status = 'running',
                owner_worker_id = $2,
                lease_until = NOW() + make_interval(secs => $3::double precision),
                execution_generation = execution_generation + 1,
                started_at = COALESCE(started_at, NOW()),
                updated_at = NOW()
            WHERE id = $1
              AND status IN ('queued', 'running')
              AND (status <> 'queued' OR pause_requested = FALSE)
              AND target_runner_id IS NULL
              AND (lease_until IS NULL OR lease_until < NOW())
            RETURNING {RUN_COLS}
            "#
        );
        let row = client
            .query_opt(&sql, &[&run_id, &worker_id, &secs])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunRow::from_row))
    }

    /// 按 generation 围栏续期 Lease；返回 `false` 说明租约已丢失，Worker 必须立即主动停止。
    pub async fn renew_lease(
        &self,
        run_id: Uuid,
        worker_id: &str,
        generation: i32,
        lease_secs: i64,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let secs = lease_secs as f64;
        let affected = client
            .execute(
                r#"
                UPDATE runs
                SET lease_until = NOW() + make_interval(secs => $4::double precision),
                    updated_at = NOW()
                WHERE id = $1 AND owner_worker_id = $2 AND execution_generation = $3
                  AND status = 'running'
                "#,
                &[&run_id, &worker_id, &generation, &secs],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    /// 挂起或结束时安全释放当前 Lease，并持久化更新后的运行上下文。
    #[allow(clippy::too_many_arguments)]
    pub async fn finish_or_suspend_lease(
        &self,
        run_id: Uuid,
        worker_id: &str,
        generation: i32,
        status: RunStatus,
        variables: &serde_json::Value,
        usage_totals: &serde_json::Value,
        error: Option<&str>,
    ) -> Result<bool, StorageError> {
        let finished_sql = if status.is_terminal() {
            "COALESCE(finished_at, NOW())"
        } else {
            "finished_at"
        };
        let status_str = status.as_str();
        let sql = format!(
            r#"
            UPDATE runs
            SET status = $4,
                variables = $5,
                usage_totals = $6,
                error = $7,
                pause_requested = CASE WHEN $4 = 'running' THEN pause_requested ELSE FALSE END,
                taken_over_by = CASE WHEN $4 IN ('succeeded', 'failed', 'cancelled') THEN NULL ELSE taken_over_by END,
                owner_worker_id = NULL,
                lease_until = NULL,
                finished_at = {finished_sql},
                updated_at = NOW()
            WHERE id = $1 AND owner_worker_id = $2 AND execution_generation = $3
            "#
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute(
                &sql,
                &[
                    &run_id,
                    &worker_id,
                    &generation,
                    &status_str,
                    variables,
                    usage_totals,
                    &error,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    #[cfg(test)]
    pub async fn update_runtime_vars(
        &self,
        run_id: Uuid,
        variables: &serde_json::Value,
        usage_totals: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET variables = $2, usage_totals = $3, updated_at = NOW() WHERE id = $1",
                &[&run_id, variables, usage_totals],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn request_pause(&self, run_id: Uuid, pause: bool) -> Result<(), StorageError> {
        self.request_pause_with_mode(run_id, pause, PauseMode::AfterCurrent)
            .await
    }

    pub async fn request_cancel(&self, run_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE runs
                SET cancel_requested = TRUE,
                    status = CASE WHEN status IN ('queued', 'paused', 'waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow') THEN 'cancelled' ELSE status END,
                    finished_at = CASE WHEN status IN ('queued', 'paused', 'waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow') THEN NOW() ELSE finished_at END,
                    updated_at = NOW()
                WHERE id = $1
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE capability_requests SET status = 'cancelled', updated_at = NOW() WHERE origin_run_id = $1 AND status IN ('requested', 'approved', 'forging')",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 在审批通过、输入提交或返工重启时把 Run 重新置为 `queued` 并清除旧 Lease。
    pub async fn requeue_run(
        &self,
        run_id: Uuid,
        variables: Option<&serde_json::Value>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE runs
                SET status = 'queued',
                    variables = COALESCE($2, variables),
                    owner_worker_id = NULL,
                    lease_until = NULL,
                    pause_requested = FALSE,
                    taken_over_by = NULL,
                    updated_at = NOW()
                WHERE id = $1 AND status IN ('waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow', 'paused', 'failed')
                "#,
                &[&run_id, &variables],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 绑定当前 Run 实际运行的沙盒实例。
    pub async fn set_sandbox_id(&self, run_id: Uuid, sandbox_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET sandbox_id = $2, updated_at = NOW() WHERE id = $1",
                &[&run_id, &sandbox_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
