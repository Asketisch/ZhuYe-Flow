//! 运行静态预览站点、MR 交付追踪与 Issue 附件仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Run 静态构建产物预览站点记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunPreviewRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub node_id: String,
    pub source_path: String,
    pub index_file: String,
    pub spa_fallback: bool,
    pub storage_prefix: String,
    pub file_count: i32,
    pub total_bytes: i64,
    pub status: String,
    pub dev_proxy_url: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RunPreviewRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            node_id: r.get("node_id"),
            source_path: r.get("source_path"),
            index_file: r.get("index_file"),
            spa_fallback: r.get("spa_fallback"),
            storage_prefix: r.get("storage_prefix"),
            file_count: r.get("file_count"),
            total_bytes: r.get("total_bytes"),
            status: r.get("status"),
            dev_proxy_url: r.get("dev_proxy_url"),
            error: r.get("error"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 代码合并请求（MR/PR）交付追踪行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MrDeliveryRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub issue_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub external_id: String,
    pub mr_url: String,
    pub source_branch: String,
    pub target_branch: String,
    pub title: String,
    pub status: String,
    pub merged_at: Option<DateTime<Utc>>,
    pub author_user_id: Option<Uuid>,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl MrDeliveryRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            issue_id: r.get("issue_id"),
            run_id: r.get("run_id"),
            repository_id: r.get("repository_id"),
            external_id: r.get("external_id"),
            mr_url: r.get("mr_url"),
            source_branch: r.get("source_branch"),
            target_branch: r.get("target_branch"),
            title: r.get("title"),
            status: r.get("status"),
            merged_at: r.get("merged_at"),
            author_user_id: r.get("author_user_id"),
            last_synced_at: r.get("last_synced_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// Issue 附件记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueAttachmentRow {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub project_id: Uuid,
    pub filename: String,
    pub media_type: String,
    pub storage_uri: String,
    pub size_bytes: i64,
    pub uploaded_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// 预览站点、MR 交付与附件仓储。
#[derive(Clone)]
pub struct PreviewsMrsRepo {
    pool: Pool,
}

impl PreviewsMrsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_preview(
        &self,
        run_id: Uuid,
        project_id: Option<Uuid>,
        node_id: &str,
        source_path: &str,
        index_file: &str,
        spa_fallback: bool,
        storage_prefix: &str,
        file_count: i32,
        total_bytes: i64,
        status: &str,
        dev_proxy_url: Option<&str>,
    ) -> Result<RunPreviewRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO run_previews (
                    id, run_id, project_id, node_id, source_path, index_file, spa_fallback,
                    storage_prefix, file_count, total_bytes, status, dev_proxy_url
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
                ON CONFLICT (run_id) DO UPDATE SET
                    node_id = EXCLUDED.node_id,
                    source_path = EXCLUDED.source_path,
                    index_file = EXCLUDED.index_file,
                    spa_fallback = EXCLUDED.spa_fallback,
                    storage_prefix = EXCLUDED.storage_prefix,
                    file_count = EXCLUDED.file_count,
                    total_bytes = EXCLUDED.total_bytes,
                    status = EXCLUDED.status,
                    dev_proxy_url = EXCLUDED.dev_proxy_url,
                    updated_at = NOW()
                RETURNING *
                "#,
                &[
                    &id,
                    &run_id,
                    &project_id,
                    &node_id,
                    &source_path,
                    &index_file,
                    &spa_fallback,
                    &storage_prefix,
                    &file_count,
                    &total_bytes,
                    &status,
                    &dev_proxy_url,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunPreviewRow::from_row(&r))
    }

    pub async fn get_preview_by_run(
        &self,
        run_id: Uuid,
    ) -> Result<Option<RunPreviewRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM run_previews WHERE run_id = $1", &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunPreviewRow::from_row))
    }

    pub async fn set_preview_status(
        &self,
        run_id: Uuid,
        status: &str,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE run_previews SET status = $2, updated_at = NOW() WHERE run_id = $1",
                &[&run_id, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_mr_delivery(
        &self,
        project_id: Uuid,
        issue_id: Option<Uuid>,
        run_id: Option<Uuid>,
        repository_id: Option<Uuid>,
        mr_url: &str,
        source_branch: &str,
        target_branch: &str,
        title: &str,
        author_user_id: Option<Uuid>,
    ) -> Result<MrDeliveryRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO mr_deliveries (
                    id, project_id, issue_id, run_id, repository_id, mr_url,
                    source_branch, target_branch, title, author_user_id
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                RETURNING *
                "#,
                &[
                    &id,
                    &project_id,
                    &issue_id,
                    &run_id,
                    &repository_id,
                    &mr_url,
                    &source_branch,
                    &target_branch,
                    &title,
                    &author_user_id,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(MrDeliveryRow::from_row(&r))
    }

    pub async fn list_mr_deliveries(
        &self,
        project_id: Option<Uuid>,
        issue_id: Option<Uuid>,
    ) -> Result<Vec<MrDeliveryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM mr_deliveries
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND ($2::uuid IS NULL OR issue_id = $2)
                ORDER BY created_at DESC LIMIT 100
                "#,
                &[&project_id, &issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(MrDeliveryRow::from_row).collect())
    }

    /// 按主键读取 MR 交付记录（供状态同步前校验项目权限）。
    pub async fn get_mr_delivery(&self, id: Uuid) -> Result<Option<MrDeliveryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_opt("SELECT * FROM mr_deliveries WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(r.as_ref().map(MrDeliveryRow::from_row))
    }

    pub async fn update_mr_status(
        &self,
        id: Uuid,
        status: &str,
    ) -> Result<Option<MrDeliveryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_opt(
                r#"
                UPDATE mr_deliveries
                SET status = $2,
                    merged_at = CASE WHEN $2 = 'merged' THEN COALESCE(merged_at, NOW()) ELSE merged_at END,
                    last_synced_at = NOW(),
                    updated_at = NOW()
                WHERE id = $1
                RETURNING *
                "#,
                &[&id, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(r.as_ref().map(MrDeliveryRow::from_row))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn add_issue_attachment(
        &self,
        issue_id: Uuid,
        project_id: Uuid,
        filename: &str,
        media_type: &str,
        storage_uri: &str,
        size_bytes: i64,
        uploaded_by: Uuid,
    ) -> Result<IssueAttachmentRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO issue_attachments (id, issue_id, project_id, filename, media_type, storage_uri, size_bytes, uploaded_by)
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                RETURNING *
                "#,
                &[&id, &issue_id, &project_id, &filename, &media_type, &storage_uri, &size_bytes, &uploaded_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueAttachmentRow {
            id: r.get("id"),
            issue_id: r.get("issue_id"),
            project_id: r.get("project_id"),
            filename: r.get("filename"),
            media_type: r.get("media_type"),
            storage_uri: r.get("storage_uri"),
            size_bytes: r.get("size_bytes"),
            uploaded_by: r.get("uploaded_by"),
            created_at: r.get("created_at"),
        })
    }

    pub async fn list_issue_attachments(
        &self,
        issue_id: Uuid,
    ) -> Result<Vec<IssueAttachmentRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM issue_attachments WHERE issue_id = $1 ORDER BY created_at ASC",
                &[&issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| IssueAttachmentRow {
                id: r.get("id"),
                issue_id: r.get("issue_id"),
                project_id: r.get("project_id"),
                filename: r.get("filename"),
                media_type: r.get("media_type"),
                storage_uri: r.get("storage_uri"),
                size_bytes: r.get("size_bytes"),
                uploaded_by: r.get("uploaded_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
