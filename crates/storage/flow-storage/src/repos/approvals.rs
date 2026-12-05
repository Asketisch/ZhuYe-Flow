//! 人工审批关口仓储（支持跨项目「待我确认」汇总与乐观锁裁决）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 审批记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub node_id: String,
    pub status: String,
    pub prompt: String,
    pub assignees: serde_json::Value,
    pub decision: Option<String>,
    pub feedback: Option<String>,
    pub reject_to: Option<String>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub lock_version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ApprovalRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            node_id: r.get("node_id"),
            status: r.get("status"),
            prompt: r.get("prompt"),
            assignees: r.get("assignees"),
            decision: r.get("decision"),
            feedback: r.get("feedback"),
            reject_to: r.get("reject_to"),
            decided_by: r.get("decided_by"),
            decided_at: r.get("decided_at"),
            lock_version: r.get("lock_version"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 审批仓储。
#[derive(Clone)]
pub struct ApprovalsRepo {
    pool: Pool,
}

impl ApprovalsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create_pending(
        &self,
        run_id: Uuid,
        project_id: Option<Uuid>,
        node_id: &str,
        prompt: &str,
        assignees: serde_json::Value,
        reject_to: Option<&str>,
    ) -> Result<ApprovalRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO approvals (id, run_id, project_id, node_id, status, prompt, assignees, reject_to)
                VALUES ($1, $2, $3, $4, 'pending', $5, $6, $7)
                RETURNING id, run_id, project_id, node_id, status, prompt, assignees, decision, feedback, reject_to, decided_by, decided_at, lock_version, created_at, updated_at
                "#,
                &[&id, &run_id, &project_id, &node_id, &prompt, &assignees, &reject_to],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ApprovalRow::from_row(&r))
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<ApprovalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, run_id, project_id, node_id, status, prompt, assignees, decision, feedback, reject_to, decided_by, decided_at, lock_version, created_at, updated_at FROM approvals WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ApprovalRow::from_row))
    }

    pub async fn list_for_user(
        &self,
        user_id: Uuid,
        is_admin: bool,
        only_pending: bool,
    ) -> Result<Vec<ApprovalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = if is_admin {
            client
                .query(
                    r#"
                    SELECT id, run_id, project_id, node_id, status, prompt, assignees, decision, feedback, reject_to, decided_by, decided_at, lock_version, created_at, updated_at
                    FROM approvals
                    WHERE ($1 = FALSE OR status = 'pending')
                    ORDER BY created_at DESC
                    "#,
                    &[&only_pending],
                )
                .await
        } else {
            client
                .query(
                    r#"
                    SELECT a.id, a.run_id, a.project_id, a.node_id, a.status, a.prompt, a.assignees, a.decision, a.feedback, a.reject_to, a.decided_by, a.decided_at, a.lock_version, a.created_at, a.updated_at
                    FROM approvals a
                    INNER JOIN project_members pm ON pm.project_id = a.project_id
                    WHERE pm.user_id = $1 AND ($2 = FALSE OR a.status = 'pending')
                    ORDER BY a.created_at DESC
                    "#,
                    &[&user_id, &only_pending],
                )
                .await
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ApprovalRow::from_row).collect())
    }

    pub async fn list_by_run(&self, run_id: Uuid) -> Result<Vec<ApprovalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, run_id, project_id, node_id, status, prompt, assignees, decision, feedback, reject_to, decided_by, decided_at, lock_version, created_at, updated_at FROM approvals WHERE run_id = $1 ORDER BY created_at ASC",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ApprovalRow::from_row).collect())
    }

    /// 带乐观锁校验提交审批裁决，防止多位审批人并发覆盖同一关口。
    #[allow(clippy::too_many_arguments)]
    pub async fn decide_with_lock(
        &self,
        id: Uuid,
        expected_lock_version: i32,
        next_status: &str,
        decision: &str,
        feedback: Option<&str>,
        reject_to: Option<&str>,
        decided_by: Uuid,
    ) -> Result<ApprovalRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE approvals
                SET status = $3,
                    decision = $4,
                    feedback = $5,
                    reject_to = COALESCE($6, reject_to),
                    decided_by = $7,
                    decided_at = NOW(),
                    lock_version = lock_version + 1,
                    updated_at = NOW()
                WHERE id = $1 AND lock_version = $2 AND status = 'pending'
                RETURNING id, run_id, project_id, node_id, status, prompt, assignees, decision, feedback, reject_to, decided_by, decided_at, lock_version, created_at, updated_at
                "#,
                &[
                    &id,
                    &expected_lock_version,
                    &next_status,
                    &decision,
                    &feedback,
                    &reject_to,
                    &decided_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        row.as_ref().map(ApprovalRow::from_row).ok_or_else(|| {
            StorageError::Conflict("审批记录已被他人处理或版本已变更，请刷新重试".to_string())
        })
    }

    /// 取消指定 Run 下所有尚在等待中的审批记录。
    pub async fn cancel_pending_for_run(&self, run_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE approvals SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW() WHERE run_id = $1 AND status = 'pending'",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
