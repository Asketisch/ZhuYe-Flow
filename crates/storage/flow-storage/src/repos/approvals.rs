//! 人工审批与全节点交互池仓储（支持断点暂停、结构化等待输入、审批收件箱与乐观锁裁决）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{InteractionKind, InteractionPhase};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

const APPROVAL_COLS: &str = "id, run_id, project_id, node_id, status, interaction_kind, interaction_phase, prompt, assignees, input_schema, input_values, decision, feedback, reject_to, decided_by, decided_at, lock_version, node_attempt, created_at, updated_at";

/// 节点交互/人工审批记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub node_id: String,
    pub status: String,
    pub interaction_kind: String,
    pub interaction_phase: String,
    pub prompt: String,
    pub assignees: serde_json::Value,
    pub input_schema: serde_json::Value,
    pub input_values: serde_json::Value,
    pub decision: Option<String>,
    pub feedback: Option<String>,
    pub reject_to: Option<String>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub lock_version: i32,
    pub node_attempt: i32,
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
            interaction_kind: r.get("interaction_kind"),
            interaction_phase: r.get("interaction_phase"),
            prompt: r.get("prompt"),
            assignees: r.get("assignees"),
            input_schema: r.get("input_schema"),
            input_values: r.get("input_values"),
            decision: r.get("decision"),
            feedback: r.get("feedback"),
            reject_to: r.get("reject_to"),
            decided_by: r.get("decided_by"),
            decided_at: r.get("decided_at"),
            lock_version: r.get("lock_version"),
            node_attempt: r.get("node_attempt"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 节点交互与审批仓储。
#[derive(Clone)]
pub struct ApprovalsRepo {
    pool: Pool,
}

impl ApprovalsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 兼容旧签名：创建标准 `approval` 类型的等待记录。
    pub async fn create_pending(
        &self,
        run_id: Uuid,
        project_id: Option<Uuid>,
        node_id: &str,
        prompt: &str,
        assignees: serde_json::Value,
        reject_to: Option<&str>,
    ) -> Result<ApprovalRow, StorageError> {
        self.create_interaction(
            run_id,
            project_id,
            node_id,
            InteractionKind::Approval,
            InteractionPhase::During,
            prompt,
            assignees,
            serde_json::json!([]),
            reject_to,
            1,
        )
        .await
    }

    /// 创建统一节点交互记录（审批 / 结构化等待输入 / 断点暂停），自动废止同节点残留旧 pending 记录。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_interaction(
        &self,
        run_id: Uuid,
        project_id: Option<Uuid>,
        node_id: &str,
        kind: InteractionKind,
        phase: InteractionPhase,
        prompt: &str,
        assignees: serde_json::Value,
        input_schema: serde_json::Value,
        reject_to: Option<&str>,
        node_attempt: i32,
    ) -> Result<ApprovalRow, StorageError> {
        let id = Uuid::new_v4();
        let kind_str = kind.as_str();
        let phase_str = phase.as_str();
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
            "UPDATE approvals SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW() WHERE run_id = $1 AND node_id = $2 AND status = 'pending'",
            &[&run_id, &node_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            INSERT INTO approvals (
                id, run_id, project_id, node_id, status, interaction_kind, interaction_phase,
                prompt, assignees, input_schema, reject_to, node_attempt
            )
            VALUES ($1, $2, $3, $4, 'pending', $5, $6, $7, $8, $9, $10, $11)
            RETURNING {APPROVAL_COLS}
            "#
        );
        let r = tx
            .query_one(
                &sql,
                &[
                    &id,
                    &run_id,
                    &project_id,
                    &node_id,
                    &kind_str,
                    &phase_str,
                    &prompt,
                    &assignees,
                    &input_schema,
                    &reject_to,
                    &node_attempt,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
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
        let sql = format!("SELECT {APPROVAL_COLS} FROM approvals WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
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
            let sql = format!(
                r#"
                SELECT {APPROVAL_COLS}
                FROM approvals
                WHERE ($1 = FALSE OR status = 'pending')
                ORDER BY created_at DESC
                "#
            );
            client.query(&sql, &[&only_pending]).await
        } else {
            client
                .query(
                    r#"
                    SELECT a.id, a.run_id, a.project_id, a.node_id, a.status, a.interaction_kind, a.interaction_phase,
                           a.prompt, a.assignees, a.input_schema, a.input_values, a.decision, a.feedback, a.reject_to,
                           a.decided_by, a.decided_at, a.lock_version, a.node_attempt, a.created_at, a.updated_at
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
        let sql = format!(
            "SELECT {APPROVAL_COLS} FROM approvals WHERE run_id = $1 ORDER BY created_at ASC"
        );
        let rows = client
            .query(&sql, &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ApprovalRow::from_row).collect())
    }

    /// 带乐观锁校验提交审批裁决（兼容旧接口）。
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
        self.resolve_interaction_with_lock(
            id,
            expected_lock_version,
            next_status,
            decision,
            feedback,
            reject_to,
            None,
            decided_by,
        )
        .await
    }

    /// 带乐观锁提交节点交互结果（支持携带结构化输入值 `input_values`）。
    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_interaction_with_lock(
        &self,
        id: Uuid,
        expected_lock_version: i32,
        next_status: &str,
        decision: &str,
        feedback: Option<&str>,
        reject_to: Option<&str>,
        input_values: Option<&serde_json::Value>,
        decided_by: Uuid,
    ) -> Result<ApprovalRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE approvals
            SET status = $3,
                decision = $4,
                feedback = $5,
                reject_to = COALESCE($6, reject_to),
                input_values = COALESCE($8, input_values),
                decided_by = $7,
                decided_at = NOW(),
                lock_version = lock_version + 1,
                updated_at = NOW()
            WHERE id = $1 AND lock_version = $2 AND status = 'pending'
            RETURNING {APPROVAL_COLS}
            "#
        );
        let row = client
            .query_opt(
                &sql,
                &[
                    &id,
                    &expected_lock_version,
                    &next_status,
                    &decision,
                    &feedback,
                    &reject_to,
                    &decided_by,
                    &input_values,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        row.as_ref().map(ApprovalRow::from_row).ok_or_else(|| {
            StorageError::Conflict("交互记录已被他人处理或版本已变更，请刷新重试".to_string())
        })
    }

    /// 取消指定 Run 下所有尚在等待中的交互记录。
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

    /// 仅取消被重置子图节点集合内尚在等待中的交互记录，保留无关并行分支的待审批关口。
    pub async fn cancel_pending_for_nodes(
        &self,
        run_id: Uuid,
        node_ids: &[String],
    ) -> Result<(), StorageError> {
        if node_ids.is_empty() {
            return Ok(());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE approvals SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW() WHERE run_id = $1 AND node_id = ANY($2) AND status = 'pending'",
                &[&run_id, &node_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
