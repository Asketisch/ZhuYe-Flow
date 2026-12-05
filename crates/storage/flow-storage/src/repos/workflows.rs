//! 工作流定义、通用蓝图与发布版本快照仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::WorkflowIr;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 工作流主记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub is_blueprint: bool,
    pub extends_ref: Option<String>,
    pub status: String,
    pub current_revision: i32,
    pub published_revision: Option<i32>,
    pub source_toml: String,
    pub resolved_ir: serde_json::Value,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl WorkflowRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            description: r.get("description"),
            is_blueprint: r.get("is_blueprint"),
            extends_ref: r.get("extends_ref"),
            status: r.get("status"),
            current_revision: r.get("current_revision"),
            published_revision: r.get("published_revision"),
            source_toml: r.get("source_toml"),
            resolved_ir: r.get("resolved_ir"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 工作流版本快照行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowRevisionRow {
    pub id: Uuid,
    pub workflow_id: Uuid,
    pub revision: i32,
    pub source_toml: String,
    pub resolved_ir: serde_json::Value,
    pub summary: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// 工作流仓储。
#[derive(Clone)]
pub struct WorkflowsRepo {
    pool: Pool,
}

impl WorkflowsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_workflow(
        &self,
        project_id: Option<Uuid>,
        is_blueprint: bool,
        extends_ref: Option<&str>,
        source_toml: &str,
        resolved_ir: &WorkflowIr,
        created_by: Option<Uuid>,
        publish: bool,
    ) -> Result<WorkflowRow, StorageError> {
        let ir_json =
            serde_json::to_value(resolved_ir).map_err(|e| StorageError::Backend(e.to_string()))?;
        let status = if publish { "published" } else { "draft" };
        let id = Uuid::new_v4();

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let r = tx
            .query_one(
                r#"
                INSERT INTO workflows (
                    id, project_id, key, name, description, is_blueprint, extends_ref, status,
                    current_revision, published_revision, source_toml, resolved_ir, created_by
                ) VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8,
                    1, CASE WHEN $8 = 'published' THEN 1 ELSE NULL END, $9, $10, $11
                )
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET
                    name = EXCLUDED.name,
                    description = EXCLUDED.description,
                    extends_ref = EXCLUDED.extends_ref,
                    source_toml = EXCLUDED.source_toml,
                    resolved_ir = EXCLUDED.resolved_ir,
                    current_revision = workflows.current_revision + 1,
                    status = CASE WHEN $8 = 'published' THEN 'published' ELSE workflows.status END,
                    published_revision = CASE WHEN $8 = 'published' THEN workflows.current_revision + 1 ELSE workflows.published_revision END,
                    updated_at = NOW()
                RETURNING id, project_id, key, name, description, is_blueprint, extends_ref, status, current_revision, published_revision, source_toml, resolved_ir, created_by, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &resolved_ir.key,
                    &resolved_ir.name,
                    &resolved_ir.description,
                    &is_blueprint,
                    &extends_ref,
                    &status,
                    &source_toml,
                    &ir_json,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let wf = WorkflowRow::from_row(&r);
        let rev_id = Uuid::new_v4();
        let summary = if publish {
            "发布修订"
        } else {
            "保存草稿"
        };
        tx.execute(
            r#"
            INSERT INTO workflow_revisions (id, workflow_id, revision, source_toml, resolved_ir, summary, created_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
            &[
                &rev_id,
                &wf.id,
                &wf.current_revision,
                &source_toml,
                &ir_json,
                &summary,
                &created_by,
            ],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(wf)
    }

    pub async fn list_for_project(
        &self,
        project_id: Option<Uuid>,
        include_blueprints: bool,
    ) -> Result<Vec<WorkflowRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, key, name, description, is_blueprint, extends_ref, status, current_revision, published_revision, source_toml, resolved_ir, created_by, created_at, updated_at
                FROM workflows
                WHERE (project_id = $1) OR ($2 AND is_blueprint = TRUE)
                ORDER BY is_blueprint DESC, updated_at DESC
                "#,
                &[&project_id, &include_blueprints],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(WorkflowRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<WorkflowRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, key, name, description, is_blueprint, extends_ref, status, current_revision, published_revision, source_toml, resolved_ir, created_by, created_at, updated_at FROM workflows WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(WorkflowRow::from_row))
    }

    pub async fn get_by_key(
        &self,
        project_id: Option<Uuid>,
        key: &str,
    ) -> Result<Option<WorkflowRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, project_id, key, name, description, is_blueprint, extends_ref, status, current_revision, published_revision, source_toml, resolved_ir, created_by, created_at, updated_at
                FROM workflows
                WHERE key = $2 AND (project_id = $1 OR (is_blueprint = TRUE AND project_id IS NULL))
                ORDER BY CASE WHEN project_id = $1 THEN 0 ELSE 1 END
                LIMIT 1
                "#,
                &[&project_id, &key],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(WorkflowRow::from_row))
    }

    pub async fn list_revisions(
        &self,
        workflow_id: Uuid,
    ) -> Result<Vec<WorkflowRevisionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, workflow_id, revision, source_toml, resolved_ir, summary, created_by, created_at FROM workflow_revisions WHERE workflow_id = $1 ORDER BY revision DESC",
                &[&workflow_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| WorkflowRevisionRow {
                id: r.get("id"),
                workflow_id: r.get("workflow_id"),
                revision: r.get("revision"),
                source_toml: r.get("source_toml"),
                resolved_ir: r.get("resolved_ir"),
                summary: r.get("summary"),
                created_by: r.get("created_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
