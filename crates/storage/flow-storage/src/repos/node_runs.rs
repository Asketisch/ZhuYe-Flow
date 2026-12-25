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
    pub sandbox_id: Option<Uuid>,
    pub container_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub failure_reason: Option<String>,
    pub current_activity: Option<String>,
    pub session_id: Option<String>,
    pub phase_timings: serde_json::Value,
    pub context_receipt: Option<serde_json::Value>,
    pub rollout_uri: Option<String>,
}

const NODE_RUN_COLS: &str = "id, run_id, node_id, attempt, rework_count, status, is_finally, phase, interaction_phase, git_head_sha, outputs, gate_result, route_decision, usage, error, started_at, finished_at, created_at, updated_at, sandbox_id, container_name, duration_ms, failure_reason, current_activity, session_id, phase_timings, context_receipt, rollout_uri";

const EVENT_COLS: &str = "seq, run_id, node_id, category, event_type, payload, created_at, attempt, span_id, parent_span_id, stream, truncated, full_output_uri";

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
            sandbox_id: r.get("sandbox_id"),
            container_name: r.get("container_name"),
            duration_ms: r.get("duration_ms"),
            failure_reason: r.get("failure_reason"),
            current_activity: r.get("current_activity"),
            session_id: r.get("session_id"),
            phase_timings: r.get("phase_timings"),
            context_receipt: r.get("context_receipt"),
            rollout_uri: r.get("rollout_uri"),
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
    #[serde(default)]
    pub attempt: Option<i32>,
    #[serde(default)]
    pub span_id: Option<String>,
    #[serde(default)]
    pub parent_span_id: Option<String>,
    #[serde(default)]
    pub stream: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub full_output_uri: Option<String>,
}

impl RunEventRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            seq: r.get("seq"),
            run_id: r.get("run_id"),
            node_id: r.get("node_id"),
            category: r.get("category"),
            event_type: r.get("event_type"),
            payload: r.get("payload"),
            created_at: r.get("created_at"),
            attempt: r.get("attempt"),
            span_id: r.get("span_id"),
            parent_span_id: r.get("parent_span_id"),
            stream: r.get("stream"),
            truncated: r.get("truncated"),
            full_output_uri: r.get("full_output_uri"),
        }
    }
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
        let sql = format!(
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
                duration_ms = CASE
                    WHEN EXCLUDED.finished_at IS NOT NULL AND COALESCE(node_runs.started_at, EXCLUDED.started_at) IS NOT NULL
                    THEN GREATEST(0, (EXTRACT(EPOCH FROM (EXCLUDED.finished_at - COALESCE(node_runs.started_at, EXCLUDED.started_at))) * 1000)::bigint)
                    ELSE node_runs.duration_ms
                END,
                updated_at = NOW()
            RETURNING {NODE_RUN_COLS}
            "#
        );
        let row = client
            .query_one(
                &sql,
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

    /// 更新节点运行期细粒度观测元数据（沙箱绑定、阶段耗时、上下文回执、当前活动等）。
    #[allow(clippy::too_many_arguments)]
    pub async fn update_node_telemetry(
        &self,
        run_id: Uuid,
        node_id: &str,
        attempt: i32,
        sandbox_id: Option<Uuid>,
        container_name: Option<&str>,
        failure_reason: Option<&str>,
        current_activity: Option<&str>,
        session_id: Option<&str>,
        phase_timings: Option<&serde_json::Value>,
        context_receipt: Option<&serde_json::Value>,
        rollout_uri: Option<&str>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE node_runs SET
                    sandbox_id = COALESCE($4, sandbox_id),
                    container_name = COALESCE($5, container_name),
                    failure_reason = COALESCE($6, failure_reason),
                    current_activity = COALESCE($7, current_activity),
                    session_id = COALESCE($8, session_id),
                    phase_timings = COALESCE($9, phase_timings),
                    context_receipt = COALESCE($10, context_receipt),
                    rollout_uri = COALESCE($11, rollout_uri),
                    updated_at = NOW()
                WHERE run_id = $1 AND node_id = $2 AND attempt = $3
                "#,
                &[
                    &run_id,
                    &node_id,
                    &attempt,
                    &sandbox_id,
                    &container_name,
                    &failure_reason,
                    &current_activity,
                    &session_id,
                    &phase_timings,
                    &context_receipt,
                    &rollout_uri,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_node_runs(&self, run_id: Uuid) -> Result<Vec<NodeRunRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {NODE_RUN_COLS} FROM node_runs WHERE run_id = $1 ORDER BY created_at ASC, attempt ASC"
        );
        let rows = client
            .query(&sql, &[&run_id])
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
        let sql = format!(
            "SELECT {EVENT_COLS} FROM run_events WHERE run_id = $1 AND seq > $2 ORDER BY seq ASC LIMIT $3"
        );
        let rows = client
            .query(&sql, &[&run_id, &after_seq, &limit])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunEventRow::from_row).collect())
    }

    /// 尾查指定节点（或整次 Run）的**最新** `limit` 条事件并按时间正序返回。
    pub async fn list_events_tail(
        &self,
        run_id: Uuid,
        node_id: Option<&str>,
        attempt: Option<i32>,
        limit: i64,
    ) -> Result<Vec<RunEventRow>, StorageError> {
        let capped = limit.clamp(1, 2000);
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {EVENT_COLS} FROM run_events \
             WHERE run_id = $1 \
               AND ($2::text IS NULL OR node_id = $2) \
               AND ($3::int IS NULL OR attempt = $3) \
             ORDER BY seq DESC LIMIT $4"
        );
        let rows = client
            .query(&sql, &[&run_id, &node_id, &attempt, &capped])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut items: Vec<RunEventRow> = rows.iter().map(RunEventRow::from_row).collect();
        items.reverse();
        Ok(items)
    }

    /// 按节点聚合事件总数与工具调用计数（供大节点进度总览）。
    pub async fn count_events_by_node(
        &self,
        run_id: Uuid,
    ) -> Result<std::collections::BTreeMap<String, (i64, i64)>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT node_id, COUNT(*)::bigint, COUNT(*) FILTER (WHERE category = 'tool' AND event_type NOT LIKE '%delta%')::bigint \
                 FROM run_events WHERE run_id = $1 AND node_id IS NOT NULL GROUP BY node_id",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut map = std::collections::BTreeMap::new();
        for r in rows {
            map.insert(
                r.get::<_, String>(0),
                (r.get::<_, i64>(1), r.get::<_, i64>(2)),
            );
        }
        Ok(map)
    }
}
