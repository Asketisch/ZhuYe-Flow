//! AI 定时任务扩展、执行追溯与共享定时任务市场仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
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
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ScheduleExtRow {
    fn from_row(r: &Row) -> Self {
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

/// 共享定时任务市场模板行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedScheduleTaskRow {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub tags_json: serde_json::Value,
    pub cron_expr: String,
    pub task_mode: String,
    pub prompt_template: String,
    pub workflow_key: String,
    pub parameters_json: serde_json::Value,
    pub author_user_id: Option<Uuid>,
    pub latest_version: i32,
    pub install_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 共享定时任务版本快照行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedScheduleVersionRow {
    pub id: Uuid,
    pub shared_task_id: Uuid,
    pub version: i32,
    pub spec_json: serde_json::Value,
    pub changelog: String,
    pub published_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// 扩展定时调度与共享市场仓储。
#[derive(Clone)]
pub struct SchedulesExtRepo {
    pool: Pool,
}

impl SchedulesExtRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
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

    pub async fn list_due_extended(&self) -> Result<Vec<ScheduleExtRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedules WHERE enabled = TRUE AND (next_run_at IS NULL OR next_run_at <= NOW()) ORDER BY next_run_at ASC NULLS FIRST LIMIT 50",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleExtRow::from_row).collect())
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

    #[allow(clippy::too_many_arguments)]
    pub async fn publish_shared_task(
        &self,
        slug: &str,
        name: &str,
        description: &str,
        category: &str,
        tags_json: serde_json::Value,
        cron_expr: &str,
        task_mode: &str,
        prompt_template: &str,
        workflow_key: &str,
        parameters_json: serde_json::Value,
        author_user_id: Uuid,
        changelog: &str,
    ) -> Result<SharedScheduleTaskRow, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let r = tx
            .query_one(
                r#"
                INSERT INTO shared_schedule_tasks (
                    id, slug, name, description, category, tags_json, cron_expr, task_mode,
                    prompt_template, workflow_key, parameters_json, author_user_id, latest_version
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,1)
                ON CONFLICT (slug) DO UPDATE SET
                    name = EXCLUDED.name,
                    description = EXCLUDED.description,
                    category = EXCLUDED.category,
                    tags_json = EXCLUDED.tags_json,
                    cron_expr = EXCLUDED.cron_expr,
                    task_mode = EXCLUDED.task_mode,
                    prompt_template = EXCLUDED.prompt_template,
                    workflow_key = EXCLUDED.workflow_key,
                    parameters_json = EXCLUDED.parameters_json,
                    latest_version = shared_schedule_tasks.latest_version + 1,
                    updated_at = NOW()
                RETURNING *
                "#,
                &[
                    &id,
                    &slug,
                    &name,
                    &description,
                    &category,
                    &tags_json,
                    &cron_expr,
                    &task_mode,
                    &prompt_template,
                    &workflow_key,
                    &parameters_json,
                    &author_user_id,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        let task_id: Uuid = r.get("id");
        let ver: i32 = r.get("latest_version");
        let ver_id = Uuid::new_v4();
        let spec_json = serde_json::json!({
            "cron_expr": cron_expr,
            "task_mode": task_mode,
            "prompt_template": prompt_template,
            "workflow_key": workflow_key,
            "parameters": parameters_json,
        });
        tx.execute(
            "INSERT INTO shared_schedule_versions (id, shared_task_id, version, spec_json, changelog, published_by) VALUES ($1,$2,$3,$4,$5,$6)",
            &[&ver_id, &task_id, &ver, &spec_json, &changelog, &author_user_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SharedScheduleTaskRow {
            id: task_id,
            slug: r.get("slug"),
            name: r.get("name"),
            description: r.get("description"),
            category: r.get("category"),
            tags_json: r.get("tags_json"),
            cron_expr: r.get("cron_expr"),
            task_mode: r.get("task_mode"),
            prompt_template: r.get("prompt_template"),
            workflow_key: r.get("workflow_key"),
            parameters_json: r.get("parameters_json"),
            author_user_id: r.get("author_user_id"),
            latest_version: ver,
            install_count: r.get("install_count"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_shared_tasks(&self) -> Result<Vec<SharedScheduleTaskRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM shared_schedule_tasks ORDER BY install_count DESC, updated_at DESC",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| SharedScheduleTaskRow {
                id: r.get("id"),
                slug: r.get("slug"),
                name: r.get("name"),
                description: r.get("description"),
                category: r.get("category"),
                tags_json: r.get("tags_json"),
                cron_expr: r.get("cron_expr"),
                task_mode: r.get("task_mode"),
                prompt_template: r.get("prompt_template"),
                workflow_key: r.get("workflow_key"),
                parameters_json: r.get("parameters_json"),
                author_user_id: r.get("author_user_id"),
                latest_version: r.get("latest_version"),
                install_count: r.get("install_count"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn increment_shared_install(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE shared_schedule_tasks SET install_count = install_count + 1 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
