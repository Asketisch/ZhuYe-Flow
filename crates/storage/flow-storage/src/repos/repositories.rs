//! 项目级 Git 代码仓库注册表仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::RepositorySpec;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Git 代码仓库记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepositoryRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub repo_url: String,
    pub default_branch: String,
    pub work_branch_prefix: String,
    pub credential_id: Option<Uuid>,
    pub local_path: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RepositoryRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            name: r.get("name"),
            repo_url: r.get("repo_url"),
            default_branch: r.get("default_branch"),
            work_branch_prefix: r.get("work_branch_prefix"),
            credential_id: r.get("credential_id"),
            local_path: r.get("local_path"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

const REPO_COLS: &str = "id, project_id, name, repo_url, default_branch, work_branch_prefix, credential_id, local_path, created_at, updated_at";

/// 项目关联 Git 仓库仓储。
#[derive(Clone)]
pub struct RepositoriesRepo {
    pool: Pool,
}

impl RepositoriesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 列出指定项目下已注册的全部 Git 仓库。
    pub async fn list_for_project(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<RepositoryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {REPO_COLS} FROM repositories WHERE project_id = $1 ORDER BY created_at DESC"
        );
        let rows = client
            .query(&sql, &[&project_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RepositoryRow::from_row).collect())
    }

    /// 按主键查询仓库记录。
    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<RepositoryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {REPO_COLS} FROM repositories WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RepositoryRow::from_row))
    }

    /// 在项目作用域内按 UUID 字符串或仓库名称查找仓库。
    pub async fn find_by_ref(
        &self,
        project_id: Uuid,
        repo_ref: &str,
    ) -> Result<Option<RepositoryRow>, StorageError> {
        if let Ok(uuid) = Uuid::parse_str(repo_ref.trim()) {
            let found = self.get_by_id(uuid).await?;
            if let Some(r) = found
                && r.project_id == project_id
            {
                return Ok(Some(r));
            }
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {REPO_COLS} FROM repositories WHERE project_id = $1 AND name = $2 LIMIT 1"
        );
        let row = client
            .query_opt(&sql, &[&project_id, &repo_ref.trim()])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RepositoryRow::from_row))
    }

    /// 新增或更新项目代码仓库（按 `(project_id, name)` 幂等覆盖或指定 `id` 更新）。
    pub async fn upsert(&self, spec: &RepositorySpec) -> Result<RepositoryRow, StorageError> {
        let id = spec.id.unwrap_or_else(Uuid::new_v4);
        let default_branch = if spec.default_branch.trim().is_empty() {
            "main"
        } else {
            spec.default_branch.trim()
        };
        let prefix = if spec.work_branch_prefix.trim().is_empty() {
            "flow/"
        } else {
            spec.work_branch_prefix.trim()
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let sql = format!(
            r#"
            INSERT INTO repositories (
                id, project_id, name, repo_url, default_branch, work_branch_prefix, credential_id, local_path
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (project_id, name) DO UPDATE SET
                repo_url = EXCLUDED.repo_url,
                default_branch = EXCLUDED.default_branch,
                work_branch_prefix = EXCLUDED.work_branch_prefix,
                credential_id = EXCLUDED.credential_id,
                local_path = EXCLUDED.local_path,
                updated_at = NOW()
            RETURNING {REPO_COLS}
            "#
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &spec.project_id,
                    &spec.name.trim(),
                    &spec.repo_url.trim(),
                    &default_branch,
                    &prefix,
                    &spec.credential_id,
                    &spec.local_path,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RepositoryRow::from_row(&row))
    }

    /// 删除指定代码仓库记录（关联 Run 的 `repository_id` 自动置空）。
    pub async fn delete(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM repositories WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
