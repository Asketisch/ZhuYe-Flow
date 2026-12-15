//! 运维与集成仓储：Webhook 触发器与审计日志（定时任务已并入 SchedulesExtRepo）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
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
