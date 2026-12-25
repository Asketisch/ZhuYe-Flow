//! 业务域治理、项目归档恢复与入组申请审批仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
use crate::StorageError;

/// 业务域记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusinessDomainRow {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub owner_user_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl BusinessDomainRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            slug: r.get("slug"),
            name: r.get("name"),
            description: r.get("description"),
            owner_user_id: r.get("owner_user_id"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 项目入组申请记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectJoinRequestRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub requester_user_id: Uuid,
    pub requested_role: String,
    pub reason: String,
    pub status: String,
    pub reviewer_user_id: Option<Uuid>,
    pub review_note: String,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ProjectJoinRequestRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            requester_user_id: r.get("requester_user_id"),
            requested_role: r.get("requested_role"),
            reason: r.get("reason"),
            status: r.get("status"),
            reviewer_user_id: r.get("reviewer_user_id"),
            review_note: r.get("review_note"),
            reviewed_at: r.get("reviewed_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 业务域分配历史条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainAssignmentRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub business_domain_id: Option<Uuid>,
    pub assigned_by: Option<Uuid>,
    pub note: String,
    pub created_at: DateTime<Utc>,
}

/// 治理与组织结构仓储。
#[derive(Clone)]
pub struct GovernanceRepo {
    pool: Pool,
}

impl GovernanceRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn list_business_domains(&self) -> Result<Vec<BusinessDomainRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, slug, name, description, owner_user_id, created_at, updated_at FROM business_domains ORDER BY created_at DESC",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(BusinessDomainRow::from_row).collect())
    }

    pub async fn create_business_domain(
        &self,
        slug: &str,
        name: &str,
        description: &str,
        owner_user_id: Option<Uuid>,
    ) -> Result<BusinessDomainRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO business_domains (id, slug, name, description, owner_user_id)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id, slug, name, description, owner_user_id, created_at, updated_at
                "#,
                &[&id, &slug, &name, &description, &owner_user_id],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(BusinessDomainRow::from_row(&r))
    }

    pub async fn delete_business_domain(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM business_domains WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn assign_project_domain(
        &self,
        project_id: Uuid,
        domain_id: Option<Uuid>,
        assigned_by: Uuid,
        note: &str,
    ) -> Result<(), StorageError> {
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
        tx.execute(
            "UPDATE projects SET business_domain_id = $2, updated_at = NOW() WHERE id = $1",
            &[&project_id, &domain_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.execute(
            "INSERT INTO business_domain_assignments (id, project_id, business_domain_id, assigned_by, note) VALUES ($1, $2, $3, $4, $5)",
            &[&id, &project_id, &domain_id, &assigned_by, &note],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_domain_assignments(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<DomainAssignmentRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, business_domain_id, assigned_by, note, created_at FROM business_domain_assignments WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| DomainAssignmentRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                business_domain_id: r.get("business_domain_id"),
                assigned_by: r.get("assigned_by"),
                note: r.get("note"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn set_project_archived(
        &self,
        project_id: Uuid,
        archived: bool,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = if archived {
            "UPDATE projects SET archived_at = NOW(), updated_at = NOW() WHERE id = $1"
        } else {
            "UPDATE projects SET archived_at = NULL, updated_at = NOW() WHERE id = $1"
        };
        let n = client
            .execute(sql, &[&project_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn create_join_request(
        &self,
        project_id: Uuid,
        requester_user_id: Uuid,
        requested_role: &str,
        reason: &str,
    ) -> Result<ProjectJoinRequestRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO project_join_requests (id, project_id, requester_user_id, requested_role, reason)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id, project_id, requester_user_id, requested_role, reason, status, reviewer_user_id, review_note, reviewed_at, created_at, updated_at
                "#,
                &[&id, &project_id, &requester_user_id, &requested_role, &reason],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ProjectJoinRequestRow::from_row(&r))
    }

    pub async fn list_join_requests(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<ProjectJoinRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, requester_user_id, requested_role, reason, status, reviewer_user_id, review_note, reviewed_at, created_at, updated_at FROM project_join_requests WHERE project_id = $1 ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ProjectJoinRequestRow::from_row).collect())
    }

    pub async fn get_join_request_by_id(
        &self,
        request_id: Uuid,
    ) -> Result<Option<ProjectJoinRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, requester_user_id, requested_role, reason, status, reviewer_user_id, review_note, reviewed_at, created_at, updated_at FROM project_join_requests WHERE id = $1",
                &[&request_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ProjectJoinRequestRow::from_row))
    }

    pub async fn decide_join_request(
        &self,
        request_id: Uuid,
        reviewer_user_id: Uuid,
        approve: bool,
        note: &str,
    ) -> Result<Option<ProjectJoinRequestRow>, StorageError> {
        let status = if approve { "approved" } else { "rejected" };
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
            .query_opt(
                r#"
                UPDATE project_join_requests
                SET status = $2, reviewer_user_id = $3, review_note = $4, reviewed_at = NOW(), updated_at = NOW()
                WHERE id = $1 AND status = 'pending'
                RETURNING id, project_id, requester_user_id, requested_role, reason, status, reviewer_user_id, review_note, reviewed_at, created_at, updated_at
                "#,
                &[&request_id, &status, &reviewer_user_id, &note],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(r) = row else {
            return Ok(None);
        };
        let req = ProjectJoinRequestRow::from_row(&r);
        if approve {
            // 修复原因：避免审批历史申请时把已是更高权限的成员意外降级。
            tx.execute(
                r#"
                INSERT INTO project_members (project_id, user_id, role)
                VALUES ($1, $2, $3)
                ON CONFLICT (project_id, user_id) DO UPDATE SET role = CASE
                    WHEN project_members.role = 'maintainer' OR EXCLUDED.role = 'maintainer' THEN 'maintainer'
                    WHEN project_members.role = 'operator' OR EXCLUDED.role = 'operator' THEN 'operator'
                    ELSE EXCLUDED.role
                END
                "#,
                &[&req.project_id, &req.requester_user_id, &req.requested_role],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(Some(req))
    }

    pub async fn withdraw_join_request(
        &self,
        request_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE project_join_requests SET status = 'withdrawn', updated_at = NOW() WHERE id = $1 AND requester_user_id = $2 AND status = 'pending'",
                &[&request_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
