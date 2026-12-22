//! 工作流管理 Agent 介入记录持久化仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 管理 Agent 介入记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagerInterventionRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub seq: i32,
    pub trigger_kind: String,
    pub trigger_node_id: Option<String>,
    pub trigger_node_attempt: Option<i32>,
    pub status: String,
    pub harness: String,
    pub model: Option<String>,
    pub report_cache_uri: Option<String>,
    pub cached_report_count: i32,
    pub decision_action: Option<String>,
    pub decision_json: Option<Value>,
    pub summary: Option<String>,
    pub next_steps: Value,
    pub triggered_run_id: Option<Uuid>,
    pub usage: Value,
    pub error: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

const INTERVENTION_COLS: &str = "id, run_id, project_id, seq, trigger_kind, trigger_node_id, trigger_node_attempt, status, harness, model, report_cache_uri, cached_report_count, decision_action, decision_json, summary, next_steps, triggered_run_id, usage, error, started_at, finished_at, created_at";

impl ManagerInterventionRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            seq: r.get("seq"),
            trigger_kind: r.get("trigger_kind"),
            trigger_node_id: r.get("trigger_node_id"),
            trigger_node_attempt: r.get("trigger_node_attempt"),
            status: r.get("status"),
            harness: r.get("harness"),
            model: r.get("model"),
            report_cache_uri: r.get("report_cache_uri"),
            cached_report_count: r.get("cached_report_count"),
            decision_action: r.get("decision_action"),
            decision_json: r.get("decision_json"),
            summary: r.get("summary"),
            next_steps: r.get("next_steps"),
            triggered_run_id: r.get("triggered_run_id"),
            usage: r.get("usage"),
            error: r.get("error"),
            started_at: r.get("started_at"),
            finished_at: r.get("finished_at"),
            created_at: r.get("created_at"),
        }
    }
}

/// 创建介入记录入参。
pub struct NewInterventionParams<'a> {
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub seq: i32,
    pub trigger_kind: &'a str,
    pub trigger_node_id: Option<&'a str>,
    pub trigger_node_attempt: Option<i32>,
    pub status: &'a str,
    pub harness: &'a str,
    pub model: Option<&'a str>,
    pub report_cache_uri: Option<&'a str>,
    pub cached_report_count: i32,
}

/// 完成介入决策更新入参。
pub struct CompleteDecisionParams<'a> {
    pub id: Uuid,
    pub decision_action: &'a str,
    pub decision_json: &'a Value,
    pub summary: Option<&'a str>,
    pub next_steps: &'a Value,
    pub triggered_run_id: Option<Uuid>,
    pub usage: &'a Value,
}

/// 工作流管理 Agent 介入记录仓储。
#[derive(Clone)]
pub struct ManagerInterventionsRepo {
    pool: Pool,
}

impl ManagerInterventionsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 新建一条管理 Agent 介入记录（`running` 或直接 `budget_exhausted`）。
    pub async fn create(
        &self,
        p: NewInterventionParams<'_>,
    ) -> Result<ManagerInterventionRow, StorageError> {
        let id = Uuid::new_v4();
        let sql = format!(
            "INSERT INTO run_manager_interventions (id, run_id, project_id, seq, trigger_kind, trigger_node_id, trigger_node_attempt, status, harness, model, report_cache_uri, cached_report_count) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING {INTERVENTION_COLS}"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &p.run_id,
                    &p.project_id,
                    &p.seq,
                    &p.trigger_kind,
                    &p.trigger_node_id,
                    &p.trigger_node_attempt,
                    &p.status,
                    &p.harness,
                    &p.model,
                    &p.report_cache_uri,
                    &p.cached_report_count,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ManagerInterventionRow::from_row(&row))
    }

    /// 将介入记录标记为已决策完成并保存结构化决策、总结与用量。
    pub async fn complete_decision(
        &self,
        p: CompleteDecisionParams<'_>,
    ) -> Result<ManagerInterventionRow, StorageError> {
        let sql = format!(
            "UPDATE run_manager_interventions SET status = 'decided', decision_action = $2, decision_json = $3, summary = $4, next_steps = $5, triggered_run_id = $6, usage = $7, finished_at = NOW() WHERE id = $1 RETURNING {INTERVENTION_COLS}"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                &sql,
                &[
                    &p.id,
                    &p.decision_action,
                    p.decision_json,
                    &p.summary,
                    p.next_steps,
                    &p.triggered_run_id,
                    p.usage,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ManagerInterventionRow::from_row(&row))
    }

    /// 将介入记录标记为 `error` 或 `budget_exhausted`，保存错误原因与兜底动作。
    pub async fn mark_terminal(
        &self,
        id: Uuid,
        status: &str,
        fallback_action: Option<&str>,
        error: &str,
        usage: &Value,
    ) -> Result<ManagerInterventionRow, StorageError> {
        let sql = format!(
            "UPDATE run_manager_interventions SET status = $2, decision_action = $3, error = $4, usage = $5, finished_at = NOW() WHERE id = $1 RETURNING {INTERVENTION_COLS}"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(&sql, &[&id, &status, &fallback_action, &error, usage])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ManagerInterventionRow::from_row(&row))
    }

    /// 按顺序查询某次 Run 的全部管理 Agent 介入记录。
    pub async fn list_by_run(
        &self,
        run_id: Uuid,
    ) -> Result<Vec<ManagerInterventionRow>, StorageError> {
        let sql = format!(
            "SELECT {INTERVENTION_COLS} FROM run_manager_interventions WHERE run_id = $1 ORDER BY seq ASC"
        );
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(&sql, &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ManagerInterventionRow::from_row).collect())
    }

    /// 计算当前 Run 的下一条介入序号（单调递增）。
    pub async fn next_seq(&self, run_id: Uuid) -> Result<i32, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COALESCE(MAX(seq), 0) + 1 AS next_seq FROM run_manager_interventions WHERE run_id = $1",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.get("next_seq"))
    }

    /// 统计当前 Run 已消耗的故障介入次数（仅统计 `node_failed`）。
    pub async fn count_failure_interventions(&self, run_id: Uuid) -> Result<i64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COUNT(*) AS cnt FROM run_manager_interventions WHERE run_id = $1 AND trigger_kind = 'node_failed' AND status <> 'budget_exhausted'",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.get("cnt"))
    }
}
