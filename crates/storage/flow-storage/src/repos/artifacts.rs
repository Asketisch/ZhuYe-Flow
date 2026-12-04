//! 产物元数据与 `stale` 标记仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 产物记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    pub attempt: i32,
    pub name: String,
    pub relative_path: String,
    pub media_type: String,
    pub storage_uri: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub is_stale: bool,
    pub created_at: DateTime<Utc>,
}

impl ArtifactRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            node_id: r.get("node_id"),
            attempt: r.get("attempt"),
            name: r.get("name"),
            relative_path: r.get("relative_path"),
            media_type: r.get("media_type"),
            storage_uri: r.get("storage_uri"),
            sha256: r.get("sha256"),
            size_bytes: r.get("size_bytes"),
            is_stale: r.get("is_stale"),
            created_at: r.get("created_at"),
        }
    }
}

/// 产物元数据仓储。
#[derive(Clone)]
pub struct ArtifactsRepo {
    pool: Pool,
}

impl ArtifactsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_artifact(
        &self,
        run_id: Uuid,
        node_id: &str,
        attempt: i32,
        name: &str,
        relative_path: &str,
        media_type: &str,
        storage_uri: &str,
        sha256: &str,
        size_bytes: i64,
    ) -> Result<ArtifactRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO artifacts (
                    id, run_id, node_id, attempt, name, relative_path, media_type, storage_uri, sha256, size_bytes
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                RETURNING id, run_id, node_id, attempt, name, relative_path, media_type, storage_uri, sha256, size_bytes, is_stale, created_at
                "#,
                &[
                    &id,
                    &run_id,
                    &node_id,
                    &attempt,
                    &name,
                    &relative_path,
                    &media_type,
                    &storage_uri,
                    &sha256,
                    &size_bytes,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ArtifactRow::from_row(&r))
    }

    pub async fn list_for_run(
        &self,
        run_id: Uuid,
        include_stale: bool,
    ) -> Result<Vec<ArtifactRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, run_id, node_id, attempt, name, relative_path, media_type, storage_uri, sha256, size_bytes, is_stale, created_at
                FROM artifacts
                WHERE run_id = $1 AND ($2 = TRUE OR is_stale = FALSE)
                ORDER BY created_at ASC
                "#,
                &[&run_id, &include_stale],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ArtifactRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<ArtifactRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, run_id, node_id, attempt, name, relative_path, media_type, storage_uri, sha256, size_bytes, is_stale, created_at FROM artifacts WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ArtifactRow::from_row))
    }

    /// 返工时将受影响节点的旧产物标记为 `stale`，防止下游消费过期交付物。
    pub async fn mark_stale_for_nodes(
        &self,
        run_id: Uuid,
        node_ids: &[String],
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE artifacts SET is_stale = TRUE WHERE run_id = $1 AND node_id = ANY($2) AND is_stale = FALSE",
                &[&run_id, &node_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
