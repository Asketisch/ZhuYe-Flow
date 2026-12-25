#![deny(warnings)]
//! 共享定时任务市场仓储：带版本的共享任务发布、列举与安装计数。
//!
//! 与 `schedules_ext.rs` 同属调度领域，但服务的是「任务模板市场」子概念，
//! 按职责独立成文件（各自保持 ≤500 行）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::StorageError;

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

/// 共享定时任务市场仓储。
#[derive(Clone)]
pub struct SharedSchedulesRepo {
    pool: Pool,
}

use super::users::map_pg_err;

impl SharedSchedulesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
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
        is_admin: bool,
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
        // 若同名 slug 已存在，仅原作者或平台管理员允许发布新版本，防止他人劫持市场模板。
        if let Some(existing) = tx
            .query_opt(
                "SELECT author_user_id FROM shared_schedule_tasks WHERE slug = $1 FOR UPDATE",
                &[&slug],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        {
            let owner: Option<Uuid> = existing.get("author_user_id");
            if !is_admin && owner != Some(author_user_id) {
                return Err(StorageError::Conflict(format!(
                    "共享模板 slug `{slug}` 已被其他作者占用，禁止覆盖"
                )));
            }
        }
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
