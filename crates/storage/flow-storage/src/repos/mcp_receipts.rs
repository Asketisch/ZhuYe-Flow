//! MCP 网关写操作幂等回执与滑动窗口审计事件仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// MCP 幂等回执记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpReceiptRow {
    pub actor_scope_key: String,
    pub request_id: String,
    pub tool_name: String,
    pub request_fingerprint: String,
    pub state: String,
    pub response_json: Option<Value>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl McpReceiptRow {
    fn from_row(r: &Row) -> Self {
        Self {
            actor_scope_key: r.get("actor_scope_key"),
            request_id: r.get("request_id"),
            tool_name: r.get("tool_name"),
            request_fingerprint: r.get("request_fingerprint"),
            state: r.get("state"),
            response_json: r.get("response_json"),
            error_message: r.get("error_message"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// MCP 网关调用审计事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpGatewayEventRow {
    pub id: Uuid,
    pub actor_scope_key: String,
    pub tool_name: String,
    pub is_write: bool,
    pub outcome: String,
    pub request_id: Option<String>,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

/// 原子抢占幂等键的结果。
#[derive(Debug, Clone)]
pub enum McpClaimResult {
    /// 首次请求，调用方已获得执行权。
    Claimed,
    /// 同主体同 `request_id` 已存在回执（需由调用方核对参数指纹与状态）。
    Existing(McpReceiptRow),
}

pub struct McpReceiptsRepo {
    pool: Pool,
}

impl McpReceiptsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 原子抢占 `(actor_scope_key, request_id)`；若已存在则返回历史回执。
    pub async fn claim_or_fetch(
        &self,
        actor_scope_key: &str,
        request_id: &str,
        tool_name: &str,
        request_fingerprint: &str,
    ) -> Result<McpClaimResult, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let inserted = client
            .execute(
                "INSERT INTO mcp_request_receipts (actor_scope_key, request_id, tool_name, request_fingerprint, state) \
                 VALUES ($1, $2, $3, $4, 'pending') \
                 ON CONFLICT (actor_scope_key, request_id) DO NOTHING",
                &[&actor_scope_key, &request_id, &tool_name, &request_fingerprint],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if inserted > 0 {
            return Ok(McpClaimResult::Claimed);
        }
        let existing = client
            .query_opt(
                "SELECT * FROM mcp_request_receipts WHERE actor_scope_key = $1 AND request_id = $2",
                &[&actor_scope_key, &request_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::Conflict("幂等回执竞争冲突，请重试".to_string()))?;
        Ok(McpClaimResult::Existing(McpReceiptRow::from_row(&existing)))
    }

    /// 将待决回执标记为已完成并保存响应 JSON。
    pub async fn complete_receipt(
        &self,
        actor_scope_key: &str,
        request_id: &str,
        response: &Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE mcp_request_receipts \
                 SET state = 'completed', response_json = $3, error_message = NULL, updated_at = NOW() \
                 WHERE actor_scope_key = $1 AND request_id = $2",
                &[&actor_scope_key, &request_id, response],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 将待决回执标记为明确失败（未发生外部副作用时可安全换新 ID 重试）。
    pub async fn fail_receipt(
        &self,
        actor_scope_key: &str,
        request_id: &str,
        error_message: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE mcp_request_receipts \
                 SET state = 'failed', error_message = $3, updated_at = NOW() \
                 WHERE actor_scope_key = $1 AND request_id = $2",
                &[&actor_scope_key, &request_id, &error_message],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 将超时或断连导致结果不确定的回执标记为 `outcome_unknown`，阻止静默双发。
    pub async fn mark_outcome_unknown(
        &self,
        actor_scope_key: &str,
        request_id: &str,
        error_message: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE mcp_request_receipts \
                 SET state = 'outcome_unknown', error_message = $3, updated_at = NOW() \
                 WHERE actor_scope_key = $1 AND request_id = $2 AND state = 'pending'",
                &[&actor_scope_key, &request_id, &error_message],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 统计指定主体在滚动时间窗口内的写操作次数（用于每小时限流）。
    pub async fn count_recent_writes(
        &self,
        actor_scope_key: &str,
        window_minutes: i64,
    ) -> Result<i64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::bigint AS cnt FROM mcp_gateway_events \
                 WHERE actor_scope_key = $1 AND is_write = TRUE \
                   AND outcome IN ('ok', 'error') \
                   AND created_at >= NOW() - ($2::bigint * INTERVAL '1 minute')",
                &[&actor_scope_key, &window_minutes.max(1)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.get("cnt"))
    }

    /// 记录一条 MCP 网关调用审计事件。
    pub async fn record_event(
        &self,
        actor_scope_key: &str,
        tool_name: &str,
        is_write: bool,
        outcome: &str,
        request_id: Option<&str>,
        detail: &str,
    ) -> Result<(), StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let truncated: String = detail.chars().take(500).collect();
        client
            .execute(
                "INSERT INTO mcp_gateway_events (id, actor_scope_key, tool_name, is_write, outcome, request_id, detail) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[&id, &actor_scope_key, &tool_name, &is_write, &outcome, &request_id, &truncated],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 查询最近 N 条 MCP 网关调用事件（默认封顶 200 条）。
    pub async fn list_recent_events(
        &self,
        actor_scope_key: Option<&str>,
        limit: i64,
    ) -> Result<Vec<McpGatewayEventRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let capped = limit.clamp(1, 200);
        let rows = match actor_scope_key {
            Some(key) => {
                client
                    .query(
                        "SELECT * FROM mcp_gateway_events WHERE actor_scope_key = $1 \
                         ORDER BY created_at DESC LIMIT $2",
                        &[&key, &capped],
                    )
                    .await
            }
            None => {
                client
                    .query(
                        "SELECT * FROM mcp_gateway_events ORDER BY created_at DESC LIMIT $1",
                        &[&capped],
                    )
                    .await
            }
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| McpGatewayEventRow {
                id: r.get("id"),
                actor_scope_key: r.get("actor_scope_key"),
                tool_name: r.get("tool_name"),
                is_write: r.get("is_write"),
                outcome: r.get("outcome"),
                request_id: r.get("request_id"),
                detail: r.get("detail"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
