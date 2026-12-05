//! 项目与成员 RBAC 仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
use crate::StorageError;

/// 项目记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRow {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub settings: serde_json::Value,
    pub archived_at: Option<DateTime<Utc>>,
    pub business_domain_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ProjectRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            slug: r.get("slug"),
            name: r.get("name"),
            description: r.get("description"),
            settings: r.get("settings"),
            archived_at: r.get("archived_at"),
            business_domain_id: r.get("business_domain_id"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 项目成员视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMemberRow {
    pub project_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub role: String,
    pub joined_at: DateTime<Utc>,
}

/// 项目仓储。
#[derive(Clone)]
pub struct ProjectsRepo {
    pool: Pool,
}

impl ProjectsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create_project(
        &self,
        slug: &str,
        name: &str,
        description: &str,
        created_by: Uuid,
    ) -> Result<ProjectRow, StorageError> {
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

        let row = tx
            .query_one(
                r#"
                INSERT INTO projects (id, slug, name, description, created_by)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id, slug, name, description, settings, archived_at, business_domain_id, created_by, created_at, updated_at
                "#,
                &[&id, &slug, &name, &description, &created_by],
            )
            .await
            .map_err(map_pg_err)?;

        tx.execute(
            "INSERT INTO project_members (project_id, user_id, role) VALUES ($1, $2, 'owner')",
            &[&id, &created_by],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(ProjectRow::from_row(&row))
    }

    pub async fn list_for_user(
        &self,
        user_id: Uuid,
        is_admin: bool,
    ) -> Result<Vec<ProjectRow>, StorageError> {
        self.list_for_user_filtered(user_id, is_admin, false, false)
            .await
    }

    /// 按归档/发现视图过滤列出用户可见项目。
    pub async fn list_for_user_filtered(
        &self,
        user_id: Uuid,
        is_admin: bool,
        include_archived: bool,
        discover: bool,
    ) -> Result<Vec<ProjectRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = if discover {
            client
                .query(
                    "SELECT id, slug, name, description, settings, archived_at, business_domain_id, created_by, created_at, updated_at FROM projects WHERE archived_at IS NULL ORDER BY created_at DESC",
                    &[],
                )
                .await
        } else if is_admin {
            client
                .query(
                    "SELECT id, slug, name, description, settings, archived_at, business_domain_id, created_by, created_at, updated_at FROM projects WHERE ($1::bool OR archived_at IS NULL) ORDER BY created_at DESC",
                    &[&include_archived],
                )
                .await
        } else {
            client
                .query(
                    r#"
                    SELECT p.id, p.slug, p.name, p.description, p.settings, p.archived_at, p.business_domain_id, p.created_by, p.created_at, p.updated_at
                    FROM projects p
                    INNER JOIN project_members pm ON pm.project_id = p.id
                    WHERE pm.user_id = $1 AND ($2::bool OR p.archived_at IS NULL)
                    ORDER BY p.created_at DESC
                    "#,
                    &[&user_id, &include_archived],
                )
                .await
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(rows.iter().map(ProjectRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<ProjectRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, slug, name, description, settings, archived_at, business_domain_id, created_by, created_at, updated_at FROM projects WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ProjectRow::from_row))
    }

    pub async fn get_member_role(
        &self,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT role FROM project_members WHERE project_id = $1 AND user_id = $2",
                &[&project_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| r.get(0)))
    }

    pub async fn upsert_member(
        &self,
        project_id: Uuid,
        user_id: Uuid,
        role: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO project_members (project_id, user_id, role)
                VALUES ($1, $2, $3)
                ON CONFLICT (project_id, user_id) DO UPDATE SET role = EXCLUDED.role
                "#,
                &[&project_id, &user_id, &role],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn remove_member(
        &self,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute(
                "DELETE FROM project_members WHERE project_id = $1 AND user_id = $2",
                &[&project_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    pub async fn list_members(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<ProjectMemberRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT pm.project_id, pm.user_id, u.email, u.display_name, pm.role, pm.joined_at
                FROM project_members pm
                INNER JOIN users u ON u.id = pm.user_id
                WHERE pm.project_id = $1
                ORDER BY pm.joined_at ASC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| ProjectMemberRow {
                project_id: r.get("project_id"),
                user_id: r.get("user_id"),
                email: r.get("email"),
                display_name: r.get("display_name"),
                role: r.get("role"),
                joined_at: r.get("joined_at"),
            })
            .collect())
    }
}
