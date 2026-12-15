//! NodeRun 状态记录与事件流持久化查询扩展。

use chrono::{DateTime, Utc};
use flow_protocol::NodeRunStatus;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::runs::RunsRepo;
use crate::StorageError;

/// NodeRun 执行记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeRunRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub node_id: String,
    pub attempt: i32,
    pub rework_count: i32,
    pub status: String,
    pub is_finally: bool,
    pub phase: Option<String>,
    pub interaction_phase: Option<String>,
    pub git_head_sha: Option<String>,
    pub outputs: serde_json::Value,
    pub gate_result: Option<serde_json::Value>,
    pub route_decision: Option<serde_json::Value>,
    pub usage: serde_json::Value,
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl NodeRunRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            node_id: r.get("node_id"),
            attempt: r.get("attempt"),
            rework_count: r.get("rework_count"),
            status: r.get("status"),
            is_finally: r.get("is_finally"),
            phase: r.get("phase"),
            interaction_phase: r.get("interaction_phase"),
            git_head_sha: r.get("git_head_sha"),
            outputs: r.get("outputs"),
            gate_result: r.get("gate_result"),
            route_decision: r.get("route_decision"),
            usage: r.get("usage"),
            error: r.get("error"),
            started_at: r.get("started_at"),
            finished_at: r.get("finished_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 事件流持久化行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEventRow {
    pub seq: i64,
    pub run_id: Uuid,
    pub node_id: Option<String>,
    pub category: String,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

impl RunsRepo {
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_node_run(
        &self,
        run_id: Uuid,
        node_id: &str,
        attempt: i32,
        rework_count: i32,
        status: NodeRunStatus,
        is_finally: bool,
        phase: Option<&str>,
        interaction_phase: Option<&str>,
        git_head_sha: Option<&str>,
        outputs: &serde_json::Value,
        gate_result: Option<&serde_json::Value>,
        route_decision: Option<&serde_json::Value>,
        usage: &serde_json::Value,
        error: Option<&str>,
        started_at: Option<DateTime<Utc>>,
        finished_at: Option<DateTime<Utc>>,
    ) -> Result<NodeRunRow, StorageError> {
        let id = Uuid::new_v4();
        let status_str = status.as_str();
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO node_runs (
                    id, run_id, node_id, attempt, rework_count, status, is_finally, phase,
                    interaction_phase, git_head_sha, outputs, gate_result, route_decision, usage, error, started_at, finished_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
                ON CONFLICT (run_id, node_id, attempt) DO UPDATE SET
                    rework_count = EXCLUDED.rework_count,
                    status = EXCLUDED.status,
                    phase = EXCLUDED.phase,
                    interaction_phase = EXCLUDED.interaction_phase,
                    git_head_sha = COALESCE(EXCLUDED.git_head_sha, node_runs.git_head_sha),
                    outputs = EXCLUDED.outputs,
                    gate_result = EXCLUDED.gate_result,
                    route_decision = EXCLUDED.route_decision,
                    usage = EXCLUDED.usage,
                    error = EXCLUDED.error,
                    started_at = COALESCE(node_runs.started_at, EXCLUDED.started_at),
                    finished_at = EXCLUDED.finished_at,
                    updated_at = NOW()
                RETURNING id, run_id, node_id, attempt, rework_count, status, is_finally, phase, interaction_phase, git_head_sha, outputs, gate_result, route_decision, usage, error, started_at, finished_at, created_at, updated_at
                "#,
                &[
                    &id,
                    &run_id,
                    &node_id,
                    &attempt,
                    &rework_count,
                    &status_str,
                    &is_finally,
                    &phase,
                    &interaction_phase,
                    &git_head_sha,
                    outputs,
                    &gate_result,
                    &route_decision,
                    usage,
                    &error,
                    &started_at,
                    &finished_at,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(NodeRunRow::from_row(&row))
    }

    pub async fn list_node_runs(&self, run_id: Uuid) -> Result<Vec<NodeRunRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, run_id, node_id, attempt, rework_count, status, is_finally, phase, interaction_phase, git_head_sha, outputs, gate_result, route_decision, usage, error, started_at, finished_at, created_at, updated_at FROM node_runs WHERE run_id = $1 ORDER BY created_at ASC, attempt ASC",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(NodeRunRow::from_row).collect())
    }

    /// 返工时将受影响节点既有记录标记为 `reworked`，避免旧态阻塞新一轮调度。
    pub async fn mark_nodes_reworked(
        &self,
        run_id: Uuid,
        node_ids: &[String],
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = ANY($2) AND status <> 'reworked'
                "#,
                &[&run_id, &node_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_events_after(
        &self,
        run_id: Uuid,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<RunEventRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT seq, run_id, node_id, category, event_type, payload, created_at FROM run_events WHERE run_id = $1 AND seq > $2 ORDER BY seq ASC LIMIT $3",
                &[&run_id, &after_seq, &limit],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| RunEventRow {
                seq: r.get("seq"),
                run_id: r.get("run_id"),
                node_id: r.get("node_id"),
                category: r.get("category"),
                event_type: r.get("event_type"),
                payload: r.get("payload"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
