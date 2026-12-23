//! 可复用 Docker 沙箱环境模板（Profile）仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::SandboxSpec;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
use crate::StorageError;

/// 沙箱环境模板持久化行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxProfileRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub spec_json: serde_json::Value,
    pub is_default: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLS: &str = "id, project_id, key, name, description, spec_json, is_default, created_by, created_at, updated_at";

impl SandboxProfileRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            description: r.get("description"),
            spec_json: r.get("spec_json"),
            is_default: r.get("is_default"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 沙箱环境模板仓储。
#[derive(Clone)]
pub struct SandboxProfilesRepo {
    pool: Pool,
}

impl SandboxProfilesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        project_id: Option<Uuid>,
        key: &str,
        name: &str,
        description: &str,
        spec: &SandboxSpec,
        is_default: bool,
        created_by: Option<Uuid>,
    ) -> Result<SandboxProfileRow, StorageError> {
        let id = Uuid::new_v4();
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "INSERT INTO sandbox_profiles (id, project_id, key, name, description, spec_json, is_default, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {COLS}"
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &project_id,
                    &key,
                    &name,
                    &description,
                    &spec_json,
                    &is_default,
                    &created_by,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(SandboxProfileRow::from_row(&row))
    }

    pub async fn list_for_project(
        &self,
        project_id: Option<Uuid>,
        include_global: bool,
    ) -> Result<Vec<SandboxProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {COLS} FROM sandbox_profiles \
             WHERE ($1::uuid IS NULL OR project_id = $1 OR ($2::boolean AND project_id IS NULL)) \
             ORDER BY is_default DESC, created_at DESC"
        );
        let rows = client
            .query(&sql, &[&project_id, &include_global])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxProfileRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<SandboxProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {COLS} FROM sandbox_profiles WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxProfileRow::from_row))
    }

    pub async fn get_by_key(
        &self,
        project_id: Option<Uuid>,
        key: &str,
    ) -> Result<Option<SandboxProfileRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {COLS} FROM sandbox_profiles \
             WHERE key = $2 AND (project_id = $1 OR project_id IS NULL) \
             ORDER BY CASE WHEN project_id = $1 THEN 0 ELSE 1 END LIMIT 1"
        );
        let row = client
            .query_opt(&sql, &[&project_id, &key])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxProfileRow::from_row))
    }

    pub async fn update(
        &self,
        id: Uuid,
        name: &str,
        description: &str,
        spec: &SandboxSpec,
        is_default: bool,
    ) -> Result<Option<SandboxProfileRow>, StorageError> {
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE sandbox_profiles SET name = $2, description = $3, spec_json = $4, is_default = $5, updated_at = NOW() \
             WHERE id = $1 RETURNING {COLS}"
        );
        let row = client
            .query_opt(&sql, &[&id, &name, &description, &spec_json, &is_default])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxProfileRow::from_row))
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM sandbox_profiles WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
