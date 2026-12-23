//! 运行中 Agent 节点引导指令（Steering）队列仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::NodeSteerRecord;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

fn row_to_record(r: &Row) -> NodeSteerRecord {
    NodeSteerRecord {
        id: r.get("id"),
        run_id: r.get("run_id"),
        node_id: r.get("node_id"),
        node_attempt: r.get("node_attempt"),
        content: r.get("content"),
        status: r.get("status"),
        created_by: r.get("created_by"),
        delivered_at: r.get("delivered_at"),
        created_at: r.get("created_at"),
    }
}

/// 节点运行中引导队列仓储。
#[derive(Clone)]
pub struct NodeSteersRepo {
    pool: Pool,
}

impl NodeSteersRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn enqueue(
        &self,
        run_id: Uuid,
        node_id: &str,
        node_attempt: Option<i32>,
        content: &str,
        created_by: Option<Uuid>,
    ) -> Result<NodeSteerRecord, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "INSERT INTO node_steers (id, run_id, node_id, node_attempt, content, created_by) \
                 VALUES ($1, $2, $3, $4, $5, $6) \
                 RETURNING id, run_id, node_id, node_attempt, content, status, created_by, delivered_at, created_at",
                &[&id, &run_id, &node_id, &node_attempt, &content, &created_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row_to_record(&row))
    }

    pub async fn claim_queued_for_node(
        &self,
        run_id: Uuid,
        node_id: &str,
    ) -> Result<Vec<NodeSteerRecord>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "UPDATE node_steers SET status = 'delivered', delivered_at = NOW() \
                 WHERE id IN ( \
                    SELECT id FROM node_steers WHERE run_id = $1 AND node_id = $2 AND status = 'queued' \
                    ORDER BY created_at ASC FOR UPDATE SKIP LOCKED \
                 ) \
                 RETURNING id, run_id, node_id, node_attempt, content, status, created_by, delivered_at, created_at",
                &[&run_id, &node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut items: Vec<NodeSteerRecord> = rows.iter().map(row_to_record).collect();
        items.sort_by_key(|item| item.created_at);
        Ok(items)
    }

    pub async fn list_for_node(
        &self,
        run_id: Uuid,
        node_id: &str,
    ) -> Result<Vec<NodeSteerRecord>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, run_id, node_id, node_attempt, content, status, created_by, delivered_at, created_at \
                 FROM node_steers WHERE run_id = $1 AND node_id = $2 ORDER BY created_at ASC",
                &[&run_id, &node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(row_to_record).collect())
    }

    pub async fn count_for_run(
        &self,
        run_id: Uuid,
    ) -> Result<std::collections::BTreeMap<String, i64>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT node_id, COUNT(*)::bigint AS cnt FROM node_steers WHERE run_id = $1 GROUP BY node_id",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut out = std::collections::BTreeMap::new();
        for r in rows {
            out.insert(r.get::<_, String>(0), r.get::<_, i64>(1));
        }
        Ok(out)
    }

    pub async fn expire_queued_for_node(
        &self,
        run_id: Uuid,
        node_id: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let _now: DateTime<Utc> = Utc::now();
        client
            .execute(
                "UPDATE node_steers SET status = 'expired' WHERE run_id = $1 AND node_id = $2 AND status = 'queued'",
                &[&run_id, &node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
