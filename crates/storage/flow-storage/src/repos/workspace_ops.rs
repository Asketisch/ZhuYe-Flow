//! 控制面与执行面之间解耦的工作区远程协同操作队列仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 工作区协同操作请求行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceOpRow {
    pub id: Uuid,
    pub target_type: String,
    pub target_id: Uuid,
    pub op: String,
    pub payload: serde_json::Value,
    pub status: String,
    pub result: Option<serde_json::Value>,
    pub error: Option<String>,
    pub requested_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl WorkspaceOpRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            target_type: r.get("target_type"),
            target_id: r.get("target_id"),
            op: r.get("op"),
            payload: r.get("payload"),
            status: r.get("status"),
            result: r.get("result"),
            error: r.get("error"),
            requested_by: r.get("requested_by"),
            created_at: r.get("created_at"),
            finished_at: r.get("finished_at"),
        }
    }
}

const OP_COLS: &str = "id, target_type, target_id, op, payload, status, result, error, requested_by, created_at, finished_at";

/// 工作区远程操作队列仓储。
#[derive(Clone)]
pub struct WorkspaceOpsRepo {
    pool: Pool,
}

impl WorkspaceOpsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 投递一条工作区协同操作指令（返回新纪录）。
    pub async fn enqueue(
        &self,
        target_type: &str,
        target_id: Uuid,
        op: &str,
        payload: serde_json::Value,
        requested_by: Option<Uuid>,
    ) -> Result<WorkspaceOpRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "INSERT INTO workspace_ops (id, target_type, target_id, op, payload, status, requested_by) VALUES ($1, $2, $3, $4, $5, 'pending', $6) RETURNING {OP_COLS}"
        );
        let row = client
            .query_one(
                &sql,
                &[&id, &target_type, &target_id, &op, &payload, &requested_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(WorkspaceOpRow::from_row(&row))
    }

    /// Worker 原子认领下一条待处理（或租约超时遗留）的工作区操作（基于 `FOR UPDATE SKIP LOCKED`）。
    pub async fn claim_next_pending(&self) -> Result<Option<WorkspaceOpRow>, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let pick = tx
            .query_opt(
                "SELECT id FROM workspace_ops \
                 WHERE status = 'pending' OR (status = 'running' AND lease_until IS NOT NULL AND lease_until < NOW()) \
                 ORDER BY created_at ASC LIMIT 1 FOR UPDATE SKIP LOCKED",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(id_row) = pick else {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(None);
        };
        let id: Uuid = id_row.get("id");
        let sql = format!(
            "UPDATE workspace_ops SET status = 'running', lease_until = NOW() + INTERVAL '2 minutes' WHERE id = $1 RETURNING {OP_COLS}"
        );
        let row = tx
            .query_one(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(Some(WorkspaceOpRow::from_row(&row)))
    }

    /// 写入操作结果（成功或失败）并释放租约。
    pub async fn finish(
        &self,
        id: Uuid,
        succeeded: bool,
        result: Option<serde_json::Value>,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        let status = if succeeded { "succeeded" } else { "failed" };
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE workspace_ops SET status = $2, result = $3, error = $4, lease_until = NULL, finished_at = NOW() WHERE id = $1",
                &[&id, &status, &result, &error],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<WorkspaceOpRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {OP_COLS} FROM workspace_ops WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(WorkspaceOpRow::from_row))
    }
}
