//! ToolHub 工具运行指标与 `capability_requests` 评议/自迭代扩展仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

/// 工具单次调用失败记录摘要（用于自迭代排查）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolHubFailureBrief {
    pub tool_version: String,
    pub run_id: Option<Uuid>,
    pub node_id: Option<String>,
    pub duration_ms: i32,
    pub error_summary: Option<String>,
    pub invoked_at: DateTime<Utc>,
}

/// 单个 ToolHub 工具的聚合健康与运行指标。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolHubMetricsSummary {
    pub tool_id: Uuid,
    pub tool_key: String,
    pub total_invocations: i64,
    pub succeeded_invocations: i64,
    pub failed_invocations: i64,
    pub success_rate: f64,
    pub avg_duration_ms: f64,
    pub last_invoked_at: Option<DateTime<Utc>>,
    pub recent_failures: Vec<ToolHubFailureBrief>,
}

/// 记录单次 ToolHub 调用流水参数。
pub struct RecordToolInvocationParams<'a> {
    pub project_id: Option<Uuid>,
    pub tool_id: Option<Uuid>,
    pub tool_key: &'a str,
    pub tool_version: &'a str,
    pub run_id: Option<Uuid>,
    pub node_id: Option<&'a str>,
    pub ok: bool,
    pub duration_ms: i32,
    pub error_summary: Option<&'a str>,
}

/// ToolHub 指标与评议字段辅助仓储。
#[derive(Clone)]
pub struct ToolHubMetricsRepo {
    pool: Pool,
}

impl ToolHubMetricsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 写入一条工具调用指标流水并同步累加 `toolhub_tools` 计数。
    pub async fn record_invocation(
        &self,
        params: RecordToolInvocationParams<'_>,
    ) -> Result<Uuid, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "INSERT INTO toolhub_invocations \
                 (id, project_id, tool_id, tool_key, tool_version, run_id, node_id, ok, duration_ms, error_summary) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
                &[
                    &id,
                    &params.project_id,
                    &params.tool_id,
                    &params.tool_key,
                    &params.tool_version,
                    &params.run_id,
                    &params.node_id,
                    &params.ok,
                    &params.duration_ms,
                    &params.error_summary,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if let Some(tid) = params.tool_id {
            let inc_ok: i64 = if params.ok { 1 } else { 0 };
            let _ = client
                .execute(
                    "UPDATE toolhub_tools SET usage_count = usage_count + 1, success_count = success_count + $2, updated_at = NOW() WHERE id = $1",
                    &[&tid, &inc_ok],
                )
                .await;
        }
        Ok(id)
    }

    /// 查询指定工具的聚合调用指标与最近 10 条失败证据。
    pub async fn get_tool_metrics(
        &self,
        tool_id: Uuid,
        tool_key: &str,
    ) -> Result<ToolHubMetricsSummary, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let agg = client
            .query_one(
                "SELECT \
                    COUNT(*)::bigint AS total, \
                    COUNT(*) FILTER (WHERE ok)::bigint AS ok_cnt, \
                    COUNT(*) FILTER (WHERE NOT ok)::bigint AS fail_cnt, \
                    COALESCE(AVG(duration_ms)::double precision, 0.0) AS avg_ms, \
                    MAX(invoked_at) AS last_at \
                 FROM toolhub_invocations \
                 WHERE tool_id = $1 OR ($1 IS NULL AND tool_key = $2)",
                &[&tool_id, &tool_key],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let total: i64 = agg.get("total");
        let ok_cnt: i64 = agg.get("ok_cnt");
        let fail_cnt: i64 = agg.get("fail_cnt");
        let avg_ms: f64 = agg.get("avg_ms");
        let last_invoked_at: Option<DateTime<Utc>> = agg.get("last_at");

        let fail_rows = client
            .query(
                "SELECT tool_version, run_id, node_id, duration_ms, error_summary, invoked_at \
                 FROM toolhub_invocations \
                 WHERE tool_id = $1 AND NOT ok \
                 ORDER BY invoked_at DESC LIMIT 10",
                &[&tool_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let recent_failures = fail_rows
            .into_iter()
            .map(|r| ToolHubFailureBrief {
                tool_version: r.get("tool_version"),
                run_id: r.get("run_id"),
                node_id: r.get("node_id"),
                duration_ms: r.get("duration_ms"),
                error_summary: r.get("error_summary"),
                invoked_at: r.get("invoked_at"),
            })
            .collect();

        Ok(ToolHubMetricsSummary {
            tool_id,
            tool_key: tool_key.to_string(),
            total_invocations: total,
            succeeded_invocations: ok_cnt,
            failed_invocations: fail_cnt,
            success_rate: if total > 0 {
                (ok_cnt as f64) / (total as f64)
            } else {
                1.0
            },
            avg_duration_ms: avg_ms,
            last_invoked_at,
            recent_failures,
        })
    }

    /// 回填 `capability_requests` 的自迭代/多子代理评议字段。
    pub async fn set_request_council_fields(
        &self,
        request_id: Uuid,
        action: &str,
        target_tool_key: Option<&str>,
        target_tool_version: Option<&str>,
        failure_evidence: Option<&str>,
        council_verdict: Option<&Value>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE capability_requests \
                 SET action = $2, target_tool_key = $3, target_tool_version = $4, \
                     failure_evidence = $5, council_verdict = $6, updated_at = NOW() \
                 WHERE id = $1",
                &[
                    &request_id,
                    &action,
                    &target_tool_key,
                    &target_tool_version,
                    &failure_evidence,
                    &council_verdict,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
