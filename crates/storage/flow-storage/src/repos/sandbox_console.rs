//! 沙箱控制台交互会话与帧仓储（支撑 Worker 独占 docker.sock 模式下的终端/日志/指标中继）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 控制台会话行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxConsoleSessionRow {
    pub id: Uuid,
    pub sandbox_id: Uuid,
    pub kind: String,
    pub status: String,
    pub cols: i32,
    pub rows: i32,
    pub shell: String,
    pub requested_by: Option<Uuid>,
    pub worker_id: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

impl SandboxConsoleSessionRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            sandbox_id: r.get("sandbox_id"),
            kind: r.get("kind"),
            status: r.get("status"),
            cols: r.get("cols"),
            rows: r.get("rows"),
            shell: r.get("shell"),
            requested_by: r.get("requested_by"),
            worker_id: r.get("worker_id"),
            error: r.get("error"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
            closed_at: r.get("closed_at"),
        }
    }
}

/// 控制台数据帧行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxConsoleFrameRow {
    pub seq: i64,
    pub session_id: Uuid,
    pub direction: String,
    pub data: String,
    pub created_at: DateTime<Utc>,
}

impl SandboxConsoleFrameRow {
    fn from_row(r: &Row) -> Self {
        Self {
            seq: r.get("seq"),
            session_id: r.get("session_id"),
            direction: r.get("direction"),
            data: r.get("data"),
            created_at: r.get("created_at"),
        }
    }
}

const SESSION_COLS: &str = "id, sandbox_id, kind, status, cols, rows, shell, requested_by, worker_id, error, created_at, updated_at, closed_at";

/// 沙箱控制台会话仓储。
#[derive(Clone)]
pub struct SandboxConsoleRepo {
    pool: Pool,
}

impl SandboxConsoleRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create_session(
        &self,
        sandbox_id: Uuid,
        kind: &str,
        cols: i32,
        rows: i32,
        shell: &str,
        requested_by: Option<Uuid>,
    ) -> Result<SandboxConsoleSessionRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "INSERT INTO sandbox_console_sessions (id, sandbox_id, kind, cols, rows, shell, requested_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {SESSION_COLS}"
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &sandbox_id,
                    &kind,
                    &cols.clamp(20, 400),
                    &rows.clamp(5, 200),
                    &shell,
                    &requested_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SandboxConsoleSessionRow::from_row(&row))
    }

    pub async fn get_session(
        &self,
        id: Uuid,
    ) -> Result<Option<SandboxConsoleSessionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {SESSION_COLS} FROM sandbox_console_sessions WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxConsoleSessionRow::from_row))
    }

    pub async fn claim_next_pending(
        &self,
        worker_id: &str,
    ) -> Result<Option<SandboxConsoleSessionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "WITH picked AS ( \
                SELECT id FROM sandbox_console_sessions \
                WHERE status = 'pending' OR (status = 'active' AND lease_until IS NOT NULL AND lease_until < NOW()) \
                ORDER BY created_at ASC LIMIT 1 FOR UPDATE SKIP LOCKED \
             ) UPDATE sandbox_console_sessions s \
             SET status = 'active', worker_id = $1, lease_until = NOW() + INTERVAL '10 minutes', updated_at = NOW() \
             FROM picked WHERE s.id = picked.id RETURNING {}",
            SESSION_COLS
                .split(", ")
                .map(|c| format!("s.{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let row = client
            .query_opt(&sql, &[&worker_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(SandboxConsoleSessionRow::from_row))
    }

    pub async fn close_session(
        &self,
        id: Uuid,
        status: &str,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE sandbox_console_sessions SET status = $2, error = $3, lease_until = NULL, closed_at = NOW(), updated_at = NOW() WHERE id = $1",
                &[&id, &status, &error],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn push_frame(
        &self,
        session_id: Uuid,
        direction: &str,
        data: &str,
    ) -> Result<SandboxConsoleFrameRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "INSERT INTO sandbox_console_frames (session_id, direction, data) \
                 VALUES ($1, $2, $3) RETURNING seq, session_id, direction, data, created_at",
                &[&session_id, &direction, &data],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SandboxConsoleFrameRow::from_row(&row))
    }

    pub async fn list_frames_after(
        &self,
        session_id: Uuid,
        after_seq: i64,
        directions: &[&str],
        limit: i64,
    ) -> Result<Vec<SandboxConsoleFrameRow>, StorageError> {
        let capped = limit.clamp(1, 500);
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT seq, session_id, direction, data, created_at \
                 FROM sandbox_console_frames \
                 WHERE session_id = $1 AND seq > $2 AND direction = ANY($3) \
                 ORDER BY seq ASC LIMIT $4",
                &[&session_id, &after_seq, &directions, &capped],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxConsoleFrameRow::from_row).collect())
    }

    /// 清理已关闭超过指定小时数的历史会话帧，避免表膨胀。
    pub async fn prune_old_sessions(&self, keep_hours: i64) -> Result<u64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM sandbox_console_sessions WHERE closed_at IS NOT NULL AND closed_at < NOW() - make_interval(hours => $1)",
                &[&(keep_hours.clamp(1, 720) as i32)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n)
    }
}
