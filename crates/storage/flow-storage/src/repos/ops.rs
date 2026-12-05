//! 运维与集成仓储：Webhook 触发器、定时任务调度与审计日志。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Webhook 触发器行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub workflow_id: Uuid,
    pub name: String,
    #[serde(skip_serializing)]
    pub secret_hash: String,
    pub enabled: bool,
    pub default_inputs: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 定时任务行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub workflow_id: Uuid,
    pub name: String,
    pub cron_expr: String,
    pub enabled: bool,
    pub default_inputs: serde_json::Value,
    pub last_run_at: Option<DateTime<Utc>>,
    pub next_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ScheduleRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            workflow_id: r.get("workflow_id"),
            name: r.get("name"),
            cron_expr: r.get("cron_expr"),
            enabled: r.get("enabled"),
            default_inputs: r.get("default_inputs"),
            last_run_at: r.get("last_run_at"),
            next_run_at: r.get("next_run_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 审计日志行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogRow {
    pub id: Uuid,
    pub actor_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: String,
    pub detail: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// 运维与审计仓储。
#[derive(Clone)]
pub struct OpsRepo {
    pool: Pool,
}

impl OpsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create_webhook(
        &self,
        project_id: Uuid,
        workflow_id: Uuid,
        name: &str,
        secret_hash: &str,
        default_inputs: serde_json::Value,
    ) -> Result<WebhookRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO webhooks (id, project_id, workflow_id, name, secret_hash, default_inputs)
                VALUES ($1, $2, $3, $4, $5, $6)
                RETURNING id, project_id, workflow_id, name, secret_hash, enabled, default_inputs, created_at, updated_at
                "#,
                &[&id, &project_id, &workflow_id, &name, &secret_hash, &default_inputs],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(WebhookRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            workflow_id: r.get("workflow_id"),
            name: r.get("name"),
            secret_hash: r.get("secret_hash"),
            enabled: r.get("enabled"),
            default_inputs: r.get("default_inputs"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_webhooks(&self, project_id: Uuid) -> Result<Vec<WebhookRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, workflow_id, name, secret_hash, enabled, default_inputs, created_at, updated_at FROM webhooks WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| WebhookRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                workflow_id: r.get("workflow_id"),
                name: r.get("name"),
                secret_hash: r.get("secret_hash"),
                enabled: r.get("enabled"),
                default_inputs: r.get("default_inputs"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn get_webhook(&self, id: Uuid) -> Result<Option<WebhookRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, workflow_id, name, secret_hash, enabled, default_inputs, created_at, updated_at FROM webhooks WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| WebhookRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            workflow_id: r.get("workflow_id"),
            name: r.get("name"),
            secret_hash: r.get("secret_hash"),
            enabled: r.get("enabled"),
            default_inputs: r.get("default_inputs"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }))
    }

    pub async fn create_schedule(
        &self,
        project_id: Uuid,
        workflow_id: Uuid,
        name: &str,
        cron_expr: &str,
        default_inputs: serde_json::Value,
        next_run_at: DateTime<Utc>,
    ) -> Result<ScheduleRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO schedules (id, project_id, workflow_id, name, cron_expr, default_inputs, next_run_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                RETURNING id, project_id, workflow_id, name, cron_expr, enabled, default_inputs, last_run_at, next_run_at, created_at, updated_at
                "#,
                &[&id, &project_id, &workflow_id, &name, &cron_expr, &default_inputs, &next_run_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ScheduleRow::from_row(&r))
    }

    pub async fn list_schedules(&self, project_id: Uuid) -> Result<Vec<ScheduleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, workflow_id, name, cron_expr, enabled, default_inputs, last_run_at, next_run_at, created_at, updated_at FROM schedules WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleRow::from_row).collect())
    }

    pub async fn list_due_schedules(&self) -> Result<Vec<ScheduleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, workflow_id, name, cron_expr, enabled, default_inputs, last_run_at, next_run_at, created_at, updated_at FROM schedules WHERE enabled = TRUE AND next_run_at IS NOT NULL AND next_run_at <= NOW()",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleRow::from_row).collect())
    }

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

    pub async fn get_schedule(&self, id: Uuid) -> Result<Option<ScheduleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, workflow_id, name, cron_expr, enabled, default_inputs, last_run_at, next_run_at, created_at, updated_at FROM schedules WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ScheduleRow::from_row))
    }

    pub async fn toggle_schedule(
        &self,
        id: Uuid,
        enabled: bool,
    ) -> Result<ScheduleRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "UPDATE schedules SET enabled = $2, updated_at = NOW() WHERE id = $1 RETURNING id, project_id, workflow_id, name, cron_expr, enabled, default_inputs, last_run_at, next_run_at, created_at, updated_at",
                &[&id, &enabled],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        row.as_ref()
            .map(ScheduleRow::from_row)
            .ok_or_else(|| StorageError::NotFound("定时任务不存在".to_string()))
    }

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

    pub async fn delete_webhook(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM webhooks WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn record_audit(
        &self,
        actor_user_id: Option<Uuid>,
        project_id: Option<Uuid>,
        action: &str,
        resource_type: &str,
        resource_id: &str,
        detail: serde_json::Value,
    ) -> Result<(), StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO audit_logs (id, actor_user_id, project_id, action, resource_type, resource_id, detail)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                "#,
                &[&id, &actor_user_id, &project_id, &action, &resource_type, &resource_id, &detail],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_audit_logs(
        &self,
        project_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<AuditLogRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, actor_user_id, project_id, action, resource_type, resource_id, detail, created_at FROM audit_logs WHERE ($1::uuid IS NULL OR project_id = $1) ORDER BY created_at DESC LIMIT $2",
                &[&project_id, &limit],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| AuditLogRow {
                id: r.get("id"),
                actor_user_id: r.get("actor_user_id"),
                project_id: r.get("project_id"),
                action: r.get("action"),
                resource_type: r.get("resource_type"),
                resource_id: r.get("resource_id"),
                detail: r.get("detail"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
