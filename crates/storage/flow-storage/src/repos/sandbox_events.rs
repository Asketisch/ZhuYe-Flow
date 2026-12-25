//! 沙箱生命周期与出口拦截审计事件仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_domain::redact_json_value;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 沙箱事件记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxEventRow {
    pub seq: i64,
    pub sandbox_id: Uuid,
    pub run_id: Option<Uuid>,
    pub event_type: String,
    pub level: String,
    pub message: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

impl SandboxEventRow {
    fn from_row(r: &Row) -> Self {
        Self {
            seq: r.get("seq"),
            sandbox_id: r.get("sandbox_id"),
            run_id: r.get("run_id"),
            event_type: r.get("event_type"),
            level: r.get("level"),
            message: r.get("message"),
            payload: r.get("payload"),
            created_at: r.get("created_at"),
        }
    }
}

/// 沙箱事件仓储。
#[derive(Clone)]
pub struct SandboxEventsRepo {
    pool: Pool,
}

impl SandboxEventsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn append(
        &self,
        sandbox_id: Uuid,
        run_id: Option<Uuid>,
        event_type: &str,
        level: &str,
        message: &str,
        payload: serde_json::Value,
    ) -> Result<SandboxEventRow, StorageError> {
        let safe_level = match level {
            "debug" | "info" | "warn" | "error" => level,
            _ => "info",
        };
        let safe_message = flow_domain::redact_secrets(message);
        let safe_payload = redact_json_value(&payload);
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "INSERT INTO sandbox_events (sandbox_id, run_id, event_type, level, message, payload) \
                 VALUES ($1, $2, $3, $4, $5, $6) \
                 RETURNING seq, sandbox_id, run_id, event_type, level, message, payload, created_at",
                &[&sandbox_id, &run_id, &event_type, &safe_level, &safe_message, &safe_payload],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SandboxEventRow::from_row(&row))
    }

    pub async fn list_recent(
        &self,
        sandbox_id: Uuid,
        limit: i64,
    ) -> Result<Vec<SandboxEventRow>, StorageError> {
        let capped = limit.clamp(1, 500);
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT seq, sandbox_id, run_id, event_type, level, message, payload, created_at \
                 FROM sandbox_events WHERE sandbox_id = $1 ORDER BY seq DESC LIMIT $2",
                &[&sandbox_id, &capped],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(SandboxEventRow::from_row).collect())
    }
}
