//! Agent 节点运行时环境配置仓储（`agent_runtime_profiles`）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::AgentRuntimeProfileSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// `agent_runtime_profiles` 单行记录 DTO。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRuntimeProfileRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub spec_json: Value,
    pub is_builtin: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn map_row(row: &Row) -> AgentRuntimeProfileRow {
    AgentRuntimeProfileRow {
        id: row.get("id"),
        project_id: row.get("project_id"),
        key: row.get("key"),
        name: row.get("name"),
        description: row.get("description"),
        spec_json: row.get("spec_json"),
        is_builtin: row.get("is_builtin"),
        created_by: row.get("created_by"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

/// Agent 运行时环境模板仓储。
#[derive(Clone)]
pub struct RuntimeProfilesRepo {
    pool: Pool,
}

impl RuntimeProfilesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 列出指定项目可见的运行时配置（含平台全局 `project_id IS NULL` 条目）。
    pub async fn list_visible(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<AgentRuntimeProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM agent_runtime_profiles
                WHERE ($1::uuid IS NULL AND project_id IS NULL)
                   OR project_id IS NULL
                   OR project_id = $1
                ORDER BY (project_id IS NOT NULL) DESC, key ASC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(map_row).collect())
    }

    /// 按主键查询单条运行时配置。
    pub async fn get_by_id(
        &self,
        id: Uuid,
    ) -> Result<Option<AgentRuntimeProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM agent_runtime_profiles WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(map_row))
    }

    /// 幂等创建或更新运行时配置。
    pub async fn upsert(
        &self,
        project_id: Option<Uuid>,
        spec: &AgentRuntimeProfileSpec,
        is_builtin: bool,
        created_by: Option<Uuid>,
    ) -> Result<AgentRuntimeProfileRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::InvalidInput(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO agent_runtime_profiles (id, project_id, key, name, description, spec_json, is_builtin, created_by)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET
                    name = EXCLUDED.name,
                    description = EXCLUDED.description,
                    spec_json = EXCLUDED.spec_json,
                    updated_at = NOW()
                RETURNING *
                "#,
                &[
                    &id,
                    &project_id,
                    &spec.key,
                    &spec.name,
                    &spec.description,
                    &spec_json,
                    &is_builtin,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(map_row(&row))
    }

    /// 按主键更新已有运行时配置。
    pub async fn update_by_id(
        &self,
        id: Uuid,
        spec: &AgentRuntimeProfileSpec,
    ) -> Result<Option<AgentRuntimeProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::InvalidInput(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE agent_runtime_profiles
                SET name = $2, description = $3, spec_json = $4, updated_at = NOW()
                WHERE id = $1
                RETURNING *
                "#,
                &[&id, &spec.name, &spec.description, &spec_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(map_row))
    }

    /// 删除运行时配置。
    pub async fn delete_by_id(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM agent_runtime_profiles WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
