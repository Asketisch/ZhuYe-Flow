//! AI 定时任务扩展、执行追溯与共享定时任务市场仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 带 AI Prompt 与通知绑定的扩展定时任务记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleExtRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub workflow_id: Uuid,
    pub name: String,
    pub cron_expr: String,
    pub enabled: bool,
    pub default_inputs: serde_json::Value,
    pub task_mode: String,
    pub prompt_template: String,
    pub assistant_executor: Option<String>,
    pub assistant_model: Option<String>,
    pub timeout_minutes: i32,
    pub parameters_json: serde_json::Value,
    pub notification_bot_ids: serde_json::Value,
    pub source_shared_id: Option<Uuid>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub next_run_at: Option<DateTime<Utc>>,
    pub check_script: Option<String>,
    pub ends_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub end_reason: Option<String>,
    pub failure_streak: i32,
    pub last_failure_kind: Option<String>,
    pub backoff_until: Option<DateTime<Utc>>,
    pub paused_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ScheduleExtRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            workflow_id: r.get("workflow_id"),
            name: r.get("name"),
            cron_expr: r.get("cron_expr"),
            enabled: r.get("enabled"),
            default_inputs: r.get("default_inputs"),
            task_mode: r.get("task_mode"),
            prompt_template: r.get("prompt_template"),
            assistant_executor: r.get("assistant_executor"),
            assistant_model: r.get("assistant_model"),
            timeout_minutes: r.get("timeout_minutes"),
            parameters_json: r.get("parameters_json"),
            notification_bot_ids: r.get("notification_bot_ids"),
            source_shared_id: r.get("source_shared_id"),
            last_run_at: r.get("last_run_at"),
            next_run_at: r.get("next_run_at"),
            check_script: r.get("check_script"),
            ends_at: r.get("ends_at"),
            ended_at: r.get("ended_at"),
            end_reason: r.get("end_reason"),
            failure_streak: r.get("failure_streak"),
            last_failure_kind: r.get("last_failure_kind"),
            backoff_until: r.get("backoff_until"),
            paused_reason: r.get("paused_reason"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 定时任务执行轨迹行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleExecRow {
    pub id: Uuid,
    pub schedule_id: Uuid,
    pub project_id: Uuid,
    pub run_id: Option<Uuid>,
    pub task_mode: String,
    pub status: String,
    pub summary: String,
    pub output_text: String,
    pub notification_status: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub struct SchedulesExtRepo {
    pool: Pool,
}

impl SchedulesExtRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_extended_schedule(
        &self,
        project_id: Uuid,
        workflow_id: Uuid,
        name: &str,
        cron_expr: &str,
        default_inputs: serde_json::Value,
        task_mode: &str,
        prompt_template: &str,
        assistant_executor: Option<&str>,
        assistant_model: Option<&str>,
        timeout_minutes: i32,
        parameters_json: serde_json::Value,
        notification_bot_ids: serde_json::Value,
        source_shared_id: Option<Uuid>,
        next_run_at: Option<DateTime<Utc>>,
    ) -> Result<ScheduleExtRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO schedules (
                    id, project_id, workflow_id, name, cron_expr, default_inputs,
                    task_mode, prompt_template, assistant_executor, assistant_model,
                    timeout_minutes, parameters_json, notification_bot_ids, source_shared_id, next_run_at
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
                RETURNING *
                "#,
                &[
                    &id,
                    &project_id,
                    &workflow_id,
                    &name,
                    &cron_expr,
                    &default_inputs,
                    &task_mode,
                    &prompt_template,
                    &assistant_executor,
                    &assistant_model,
                    &timeout_minutes.clamp(1, 720),
                    &parameters_json,
                    &notification_bot_ids,
                    &source_shared_id,
                    &next_run_at,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ScheduleExtRow::from_row(&r))
    }

    pub async fn list_extended_schedules(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedules WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleExtRow::from_row).collect())
    }

    pub async fn get_extended_schedule(
        &self,
        id: Uuid,
    ) -> Result<Option<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM schedules WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ScheduleExtRow::from_row))
    }

    /// 创建基础型定时任务（表唯一写入路径之一，行结构统一为 ScheduleExtRow）。
    pub async fn create_schedule(
        &self,
        project_id: Uuid,
        workflow_id: Uuid,
        name: &str,
        cron_expr: &str,
        default_inputs: serde_json::Value,
        next_run_at: DateTime<Utc>,
    ) -> Result<ScheduleExtRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "INSERT INTO schedules (id, project_id, workflow_id, name, cron_expr, default_inputs, next_run_at) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *",
                &[&id, &project_id, &workflow_id, &name, &cron_expr, &default_inputs, &next_run_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ScheduleExtRow::from_row(&row))
    }

    /// 列出项目全部定时任务（含扩展字段）。
    pub async fn list_schedules(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedules WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleExtRow::from_row).collect())
    }

    /// 推进调度游标（last_run_at = NOW，next_run_at = 指定时刻）。
    pub async fn advance_schedule(
        &self,
        id: Uuid,
        next_run_at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE schedules SET last_run_at = NOW(), next_run_at = $2, updated_at = NOW() WHERE id = $1",
                &[&id, &next_run_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 按 ID 取单个定时任务。
    pub async fn get_schedule(&self, id: Uuid) -> Result<Option<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM schedules WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ScheduleExtRow::from_row))
    }

    /// 启用/停用定时任务。
    pub async fn toggle_schedule(
        &self,
        id: Uuid,
        enabled: bool,
    ) -> Result<ScheduleExtRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "UPDATE schedules SET enabled = $2, updated_at = NOW() WHERE id = $1 RETURNING *",
                &[&id, &enabled],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        row.as_ref()
            .map(ScheduleExtRow::from_row)
            .ok_or_else(|| StorageError::NotFound("定时任务不存在".to_string()))
    }

    /// 删除定时任务。
    pub async fn delete_schedule(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM schedules WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn list_due_extended(&self) -> Result<Vec<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedules \
                 WHERE enabled = TRUE AND ended_at IS NULL \
                   AND (backoff_until IS NULL OR backoff_until <= NOW()) \
                   AND (next_run_at IS NULL OR next_run_at <= NOW()) \
                 ORDER BY next_run_at ASC NULLS FIRST LIMIT 50",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleExtRow::from_row).collect())
    }

    /// 原子认领一条到期定时任务并立即推进 `next_run_at`，避免多 Worker 并发重复触发同一调度。
    pub async fn claim_next_due_schedule<F>(
        &self,
        compute_next: F,
    ) -> Result<Option<ScheduleExtRow>, StorageError>
    where
        F: Fn(&str) -> DateTime<Utc>,
    {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let pick = tx
            .query_opt(
                "SELECT * FROM schedules \
                 WHERE enabled = TRUE AND ended_at IS NULL \
                   AND (backoff_until IS NULL OR backoff_until <= NOW()) \
                   AND (next_run_at IS NULL OR next_run_at <= NOW()) \
                 ORDER BY next_run_at ASC NULLS FIRST LIMIT 1 FOR UPDATE SKIP LOCKED",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(row) = pick else {
            tx.rollback().await.ok();
            return Ok(None);
        };
        let sched = ScheduleExtRow::from_row(&row);
        let next_run_at = compute_next(&sched.cron_expr);
        let updated = tx
            .query_one(
                "UPDATE schedules SET last_run_at = NOW(), next_run_at = $2, updated_at = NOW() WHERE id = $1 RETURNING *",
                &[&sched.id, &next_run_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(Some(ScheduleExtRow::from_row(&updated)))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_execution(
        &self,
        schedule_id: Uuid,
        project_id: Uuid,
        run_id: Option<Uuid>,
        task_mode: &str,
        status: &str,
        summary: &str,
        output_text: &str,
        notification_status: &str,
    ) -> Result<ScheduleExecRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO schedule_job_executions (
                    id, schedule_id, project_id, run_id, task_mode, status, summary, output_text, notification_status, finished_at
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9, CASE WHEN $6 = 'running' THEN NULL ELSE NOW() END)
                RETURNING *
                "#,
                &[&id, &schedule_id, &project_id, &run_id, &task_mode, &status, &summary, &output_text, &notification_status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ScheduleExecRow {
            id: r.get("id"),
            schedule_id: r.get("schedule_id"),
            project_id: r.get("project_id"),
            run_id: r.get("run_id"),
            task_mode: r.get("task_mode"),
            status: r.get("status"),
            summary: r.get("summary"),
            output_text: r.get("output_text"),
            notification_status: r.get("notification_status"),
            started_at: r.get("started_at"),
            finished_at: r.get("finished_at"),
        })
    }

    pub async fn list_executions(
        &self,
        schedule_id: Uuid,
    ) -> Result<Vec<ScheduleExecRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedule_job_executions WHERE schedule_id = $1 ORDER BY started_at DESC LIMIT 100",
                &[&schedule_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| ScheduleExecRow {
                id: r.get("id"),
                schedule_id: r.get("schedule_id"),
                project_id: r.get("project_id"),
                run_id: r.get("run_id"),
                task_mode: r.get("task_mode"),
                status: r.get("status"),
                summary: r.get("summary"),
                output_text: r.get("output_text"),
                notification_status: r.get("notification_status"),
                started_at: r.get("started_at"),
                finished_at: r.get("finished_at"),
            })
            .collect())
    }
}
