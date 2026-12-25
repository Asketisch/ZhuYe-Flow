//! 知识库连接器与检索使用审计仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::KnowledgeConnectorSummary;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 知识库连接器行（包含加密凭据）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeConnectorRow {
    pub id: Uuid,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub owner_user_id: Option<Uuid>,
    pub provider: String,
    pub name: String,
    pub description: String,
    pub base_url: String,
    pub kb_id: String,
    pub enabled: bool,
    pub config_json: serde_json::Value,
    #[serde(skip_serializing)]
    pub credentials_sealed: Option<String>,
    pub key_version: i32,
    pub last_check_status: String,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl KnowledgeConnectorRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            scope: r.get("scope"),
            project_id: r.get("project_id"),
            owner_user_id: r.get("owner_user_id"),
            provider: r.get("provider"),
            name: r.get("name"),
            description: r.get("description"),
            base_url: r.get("base_url"),
            kb_id: r.get("kb_id"),
            enabled: r.get("enabled"),
            config_json: r.get("config_json"),
            credentials_sealed: r.get("credentials_sealed"),
            key_version: r.get("key_version"),
            last_check_status: r.get("last_check_status"),
            last_checked_at: r.get("last_checked_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }

    pub fn summary(&self) -> KnowledgeConnectorSummary {
        KnowledgeConnectorSummary {
            id: self.id,
            scope: self.scope.clone(),
            project_id: self.project_id,
            owner_user_id: self.owner_user_id,
            provider: self.provider.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            base_url: self.base_url.clone(),
            kb_id: self.kb_id.clone(),
            enabled: self.enabled,
            last_check_status: self.last_check_status.clone(),
            last_checked_at: self.last_checked_at,
        }
    }
}

/// 知识库调用统计条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeUsageRow {
    pub id: Uuid,
    pub connector_id: Uuid,
    pub project_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub tool_name: String,
    pub query: String,
    pub hit_count: i32,
    pub latency_ms: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

/// 知识库连接器仓储。
#[derive(Clone)]
pub struct KnowledgeRepo {
    pool: Pool,
}

impl KnowledgeRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_connector(
        &self,
        scope: &str,
        project_id: Option<Uuid>,
        owner_user_id: Option<Uuid>,
        provider: &str,
        name: &str,
        description: &str,
        base_url: &str,
        kb_id: &str,
        config_json: serde_json::Value,
        credentials_sealed: Option<&str>,
        key_version: i32,
    ) -> Result<KnowledgeConnectorRow, StorageError> {
        self.create_connector_with_id(
            Uuid::new_v4(),
            scope,
            project_id,
            owner_user_id,
            provider,
            name,
            description,
            base_url,
            kb_id,
            config_json,
            credentials_sealed,
            key_version,
        )
        .await
    }

    /// 使用调用方预生成的固定主键写入连接器（确保 AES-GCM AAD 与主键 UUID 一致）。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_connector_with_id(
        &self,
        id: Uuid,
        scope: &str,
        project_id: Option<Uuid>,
        owner_user_id: Option<Uuid>,
        provider: &str,
        name: &str,
        description: &str,
        base_url: &str,
        kb_id: &str,
        config_json: serde_json::Value,
        credentials_sealed: Option<&str>,
        key_version: i32,
    ) -> Result<KnowledgeConnectorRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO knowledge_connectors (
                    id, scope, project_id, owner_user_id, provider, name, description,
                    base_url, kb_id, config_json, credentials_sealed, key_version
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                RETURNING *
                "#,
                &[
                    &id,
                    &scope,
                    &project_id,
                    &owner_user_id,
                    &provider,
                    &name,
                    &description,
                    &base_url,
                    &kb_id,
                    &config_json,
                    &credentials_sealed,
                    &key_version,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(KnowledgeConnectorRow::from_row(&r))
    }

    pub async fn list_connectors(
        &self,
        project_id: Option<Uuid>,
        owner_user_id: Option<Uuid>,
    ) -> Result<Vec<KnowledgeConnectorRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM knowledge_connectors
                WHERE scope = 'platform'
                   OR ($1::uuid IS NOT NULL AND project_id = $1)
                   OR ($2::uuid IS NOT NULL AND owner_user_id = $2)
                ORDER BY created_at DESC
                "#,
                &[&project_id, &owner_user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(KnowledgeConnectorRow::from_row).collect())
    }

    pub async fn get_connector(
        &self,
        id: Uuid,
    ) -> Result<Option<KnowledgeConnectorRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM knowledge_connectors WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(KnowledgeConnectorRow::from_row))
    }

    pub async fn update_check_status(&self, id: Uuid, status: &str) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE knowledge_connectors SET last_check_status = $2, last_checked_at = NOW(), updated_at = NOW() WHERE id = $1",
                &[&id, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn set_enabled(&self, id: Uuid, enabled: bool) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE knowledge_connectors SET enabled = $2, updated_at = NOW() WHERE id = $1",
                &[&id, &enabled],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn delete_connector(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM knowledge_connectors WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_usage(
        &self,
        connector_id: Uuid,
        project_id: Option<Uuid>,
        user_id: Option<Uuid>,
        run_id: Option<Uuid>,
        tool_name: &str,
        query: &str,
        hit_count: i32,
        latency_ms: i32,
        status: &str,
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
                INSERT INTO knowledge_usage_events (id, connector_id, project_id, user_id, run_id, tool_name, query, hit_count, latency_ms, status)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                "#,
                &[&id, &connector_id, &project_id, &user_id, &run_id, &tool_name, &query, &hit_count, &latency_ms, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_usage(
        &self,
        connector_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<KnowledgeUsageRow>, StorageError> {
        self.list_usage_filtered(None, connector_id, limit).await
    }

    /// 按项目与可选连接器过滤知识库使用审计记录（修复原接口将 `project_id` 错传入 `connector_id` 的缺陷）。
    pub async fn list_usage_filtered(
        &self,
        project_id: Option<Uuid>,
        connector_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<KnowledgeUsageRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM knowledge_usage_events
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND ($2::uuid IS NULL OR connector_id = $2)
                ORDER BY created_at DESC
                LIMIT $3
                "#,
                &[&project_id, &connector_id, &limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| KnowledgeUsageRow {
                id: r.get("id"),
                connector_id: r.get("connector_id"),
                project_id: r.get("project_id"),
                user_id: r.get("user_id"),
                run_id: r.get("run_id"),
                tool_name: r.get("tool_name"),
                query: r.get("query"),
                hit_count: r.get("hit_count"),
                latency_ms: r.get("latency_ms"),
                status: r.get("status"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
