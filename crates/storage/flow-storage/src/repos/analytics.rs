//! 统计分析与工作流运营指标聚合仓储。

use deadpool_postgres::Pool;
use flow_protocol::{
    AnalyticsSnapshot, AnalyticsTrendPoint, BusinessDeliveryMetrics, BusinessDomainReportItem,
    WorkflowMetricItem,
};
use uuid::Uuid;

use crate::StorageError;

/// 只读运营分析与用量聚合仓储。
#[derive(Clone)]
pub struct AnalyticsRepo {
    pool: Pool,
}

impl AnalyticsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 聚合全局或指定项目的执行指标、Token 用量、返工统计与每日趋势。
    pub async fn analytics_snapshot(
        &self,
        project_id: Option<Uuid>,
        days: i32,
    ) -> Result<AnalyticsSnapshot, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let lookback = days.clamp(1, 365);

        let sum_row = client
            .query_one(
                r#"
                SELECT
                    COUNT(*)::bigint AS total_runs,
                    COUNT(*) FILTER (WHERE status IN ('queued', 'running', 'paused', 'waiting_input', 'waiting_approval'))::bigint AS active_runs,
                    COUNT(*) FILTER (WHERE status = 'succeeded')::bigint AS succeeded_runs,
                    COUNT(*) FILTER (WHERE status = 'failed')::bigint AS failed_runs,
                    COUNT(*) FILTER (WHERE status = 'cancelled')::bigint AS cancelled_runs,
                    COALESCE(AVG(EXTRACT(EPOCH FROM (finished_at - started_at)) * 1000) FILTER (WHERE finished_at IS NOT NULL AND started_at IS NOT NULL), 0)::bigint AS avg_duration_ms,
                    COALESCE(SUM(COALESCE((usage_totals->>'input_tokens')::bigint, 0)), 0)::bigint AS total_input_tokens,
                    COALESCE(SUM(COALESCE((usage_totals->>'output_tokens')::bigint, 0)), 0)::bigint AS total_output_tokens,
                    COALESCE(SUM(COALESCE((usage_totals->>'cache_read_tokens')::bigint, 0)), 0)::bigint AS total_cache_read_tokens,
                    COALESCE(SUM(COALESCE((usage_totals->>'cost_usd')::double precision, 0.0)), 0.0)::double precision AS total_cost_usd
                FROM runs
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND created_at >= NOW() - make_interval(days => $2)
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let wait_row = client
            .query_one(
                r#"
                SELECT COUNT(*)::bigint AS pending_approvals
                FROM approvals
                WHERE status = 'pending' AND ($1::uuid IS NULL OR project_id = $1)
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let rework_row = client
            .query_one(
                r#"
                SELECT COUNT(*) FILTER (WHERE nr.status = 'reworked')::bigint AS total_reworks
                FROM node_runs nr
                INNER JOIN runs r ON r.id = nr.run_id
                WHERE ($1::uuid IS NULL OR r.project_id = $1)
                  AND nr.created_at >= NOW() - make_interval(days => $2)
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let total_runs: i64 = sum_row.get("total_runs");
        let succeeded_runs: i64 = sum_row.get("succeeded_runs");
        let failed_runs: i64 = sum_row.get("failed_runs");
        let terminal = succeeded_runs + failed_runs;
        let success_rate = if terminal > 0 {
            (succeeded_runs as f64) / (terminal as f64)
        } else {
            0.0
        };

        let workflows = self.workflow_metrics(project_id, lookback).await?;

        let trend_rows = client
            .query(
                r#"
                SELECT
                    TO_CHAR(DATE_TRUNC('day', created_at AT TIME ZONE 'UTC'), 'YYYY-MM-DD') AS day,
                    COUNT(*)::bigint AS total,
                    COUNT(*) FILTER (WHERE status = 'succeeded')::bigint AS succeeded,
                    COUNT(*) FILTER (WHERE status = 'failed')::bigint AS failed,
                    COALESCE(SUM(COALESCE((usage_totals->>'input_tokens')::bigint, 0) + COALESCE((usage_totals->>'output_tokens')::bigint, 0)), 0)::bigint AS tokens,
                    COALESCE(SUM(COALESCE((usage_totals->>'cost_usd')::double precision, 0.0)), 0.0)::double precision AS cost_usd
                FROM runs
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND created_at >= NOW() - make_interval(days => $2)
                GROUP BY 1
                ORDER BY 1 ASC
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let trend = trend_rows
            .iter()
            .map(|r| AnalyticsTrendPoint {
                day: r.get("day"),
                total: r.get("total"),
                succeeded: r.get("succeeded"),
                failed: r.get("failed"),
                tokens: r.get("tokens"),
                cost_usd: r.get("cost_usd"),
            })
            .collect();

        let delivery = self.delivery_metrics(project_id, lookback).await?;
        let by_domain = self.domain_report(lookback).await?;

        Ok(AnalyticsSnapshot {
            total_runs,
            active_runs: sum_row.get("active_runs"),
            waiting_approvals: wait_row.get("pending_approvals"),
            succeeded_runs,
            failed_runs,
            cancelled_runs: sum_row.get("cancelled_runs"),
            success_rate,
            avg_duration_ms: sum_row.get("avg_duration_ms"),
            total_reworks: rework_row.get("total_reworks"),
            total_input_tokens: sum_row.get("total_input_tokens"),
            total_output_tokens: sum_row.get("total_output_tokens"),
            total_cache_read_tokens: sum_row.get("total_cache_read_tokens"),
            total_cost_usd: sum_row.get("total_cost_usd"),
            delivery,
            by_domain,
            workflows,
            trend,
        })
    }

    /// 统计工程交付效能（P50/P95 耗时、MR 合并、已关闭需求及单需求 Token）。
    pub async fn delivery_metrics(
        &self,
        project_id: Option<Uuid>,
        lookback: i32,
    ) -> Result<BusinessDeliveryMetrics, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let pct_row = client
            .query_one(
                r#"
                SELECT
                    COALESCE(percentile_disc(0.50) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (finished_at - started_at)) * 1000) FILTER (WHERE finished_at IS NOT NULL AND started_at IS NOT NULL), 0)::bigint AS p50_ms,
                    COALESCE(percentile_disc(0.95) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (finished_at - started_at)) * 1000) FILTER (WHERE finished_at IS NOT NULL AND started_at IS NOT NULL), 0)::bigint AS p95_ms,
                    COALESCE(SUM(COALESCE((usage_totals->>'input_tokens')::bigint, 0) + COALESCE((usage_totals->>'output_tokens')::bigint, 0)), 0)::bigint AS sum_tokens
                FROM runs
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND created_at >= NOW() - make_interval(days => $2)
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mr_row = client
            .query_one(
                r#"
                SELECT
                    COUNT(*) FILTER (WHERE status = 'merged')::bigint AS merged_mrs,
                    COUNT(*) FILTER (WHERE status = 'open')::bigint AS open_mrs
                FROM mr_deliveries
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND created_at >= NOW() - make_interval(days => $2)
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let issue_row = client
            .query_one(
                r#"
                SELECT COUNT(*) FILTER (WHERE status = 'done')::bigint AS closed_issues
                FROM issues
                WHERE ($1::uuid IS NULL OR project_id = $1)
                  AND updated_at >= NOW() - make_interval(days => $2)
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let closed_issues: i64 = issue_row.get("closed_issues");
        let sum_tokens: i64 = pct_row.get("sum_tokens");
        let tokens_per_issue = if closed_issues > 0 {
            (sum_tokens as f64) / (closed_issues as f64)
        } else {
            0.0
        };
        Ok(BusinessDeliveryMetrics {
            p50_execution_ms: pct_row.get("p50_ms"),
            p95_execution_ms: pct_row.get("p95_ms"),
            merged_mrs: mr_row.get("merged_mrs"),
            open_mrs: mr_row.get("open_mrs"),
            closed_issues,
            tokens_per_issue,
        })
    }

    /// 按业务域聚合成交效能、Run 成功率与成本明细。
    pub async fn domain_report(
        &self,
        lookback: i32,
    ) -> Result<Vec<BusinessDomainReportItem>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT
                    bd.id AS domain_id,
                    COALESCE(bd.name, '未归属业务域') AS domain_name,
                    COUNT(DISTINCT p.id)::bigint AS project_count,
                    COUNT(r.id)::bigint AS total_runs,
                    COUNT(r.id) FILTER (WHERE r.status = 'succeeded')::bigint AS succeeded_runs,
                    COUNT(r.id) FILTER (WHERE r.status = 'failed')::bigint AS failed_runs,
                    COALESCE((
                        SELECT COUNT(*) FROM mr_deliveries m
                        INNER JOIN projects mp ON mp.id = m.project_id
                        WHERE m.status = 'merged'
                          AND ((bd.id IS NULL AND mp.business_domain_id IS NULL) OR mp.business_domain_id = bd.id)
                          AND m.created_at >= NOW() - make_interval(days => $1)
                    ), 0)::bigint AS merged_mrs,
                    COALESCE(SUM(COALESCE((r.usage_totals->>'input_tokens')::bigint, 0) + COALESCE((r.usage_totals->>'output_tokens')::bigint, 0)), 0)::bigint AS total_tokens,
                    COALESCE(SUM(COALESCE((r.usage_totals->>'cost_usd')::double precision, 0.0)), 0.0)::double precision AS total_cost_usd,
                    COALESCE(percentile_disc(0.50) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (r.finished_at - r.started_at)) * 1000) FILTER (WHERE r.finished_at IS NOT NULL AND r.started_at IS NOT NULL), 0)::bigint AS p50_cycle_ms,
                    COALESCE(percentile_disc(0.95) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (r.finished_at - r.started_at)) * 1000) FILTER (WHERE r.finished_at IS NOT NULL AND r.started_at IS NOT NULL), 0)::bigint AS p95_cycle_ms
                FROM projects p
                LEFT JOIN business_domains bd ON bd.id = p.business_domain_id
                LEFT JOIN runs r ON r.project_id = p.id AND r.created_at >= NOW() - make_interval(days => $1)
                WHERE p.archived_at IS NULL
                GROUP BY bd.id, bd.name
                ORDER BY total_runs DESC, domain_name ASC
                "#,
                &[&lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| BusinessDomainReportItem {
                domain_id: r.get("domain_id"),
                domain_name: r.get("domain_name"),
                project_count: r.get("project_count"),
                total_runs: r.get("total_runs"),
                succeeded_runs: r.get("succeeded_runs"),
                failed_runs: r.get("failed_runs"),
                merged_mrs: r.get("merged_mrs"),
                total_tokens: r.get("total_tokens"),
                total_cost_usd: r.get("total_cost_usd"),
                p50_cycle_ms: r.get("p50_cycle_ms"),
                p95_cycle_ms: r.get("p95_cycle_ms"),
            })
            .collect())
    }

    /// 按工作流汇总执行统计与 Token 消耗。
    pub async fn workflow_metrics(
        &self,
        project_id: Option<Uuid>,
        days: i32,
    ) -> Result<Vec<WorkflowMetricItem>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let lookback = days.clamp(1, 365);
        let rows = client
            .query(
                r#"
                SELECT
                    w.id AS workflow_id,
                    w.key AS workflow_key,
                    w.name AS workflow_name,
                    COUNT(r.id)::bigint AS total_runs,
                    COUNT(r.id) FILTER (WHERE r.status = 'succeeded')::bigint AS succeeded_runs,
                    COUNT(r.id) FILTER (WHERE r.status = 'failed')::bigint AS failed_runs,
                    COUNT(r.id) FILTER (WHERE r.status = 'cancelled')::bigint AS cancelled_runs,
                    COUNT(r.id) FILTER (WHERE r.status IN ('queued', 'running', 'paused', 'waiting_input', 'waiting_approval'))::bigint AS active_runs,
                    COALESCE(AVG(EXTRACT(EPOCH FROM (r.finished_at - r.started_at)) * 1000) FILTER (WHERE r.finished_at IS NOT NULL AND r.started_at IS NOT NULL), 0)::bigint AS avg_duration_ms,
                    COALESCE(SUM(COALESCE((r.usage_totals->>'input_tokens')::bigint, 0)), 0)::bigint AS total_input_tokens,
                    COALESCE(SUM(COALESCE((r.usage_totals->>'output_tokens')::bigint, 0)), 0)::bigint AS total_output_tokens,
                    COALESCE(SUM(COALESCE((r.usage_totals->>'cost_usd')::double precision, 0.0)), 0.0)::double precision AS total_cost_usd,
                    COALESCE((
                        SELECT COUNT(*) FROM node_runs nr
                        INNER JOIN runs r2 ON r2.id = nr.run_id
                        WHERE r2.workflow_id = w.id AND nr.status = 'reworked'
                          AND r2.created_at >= NOW() - make_interval(days => $2)
                    ), 0)::bigint AS total_reworks
                FROM workflows w
                LEFT JOIN runs r ON r.workflow_id = w.id AND r.created_at >= NOW() - make_interval(days => $2)
                WHERE ($1::uuid IS NULL OR w.project_id = $1)
                GROUP BY w.id, w.key, w.name
                ORDER BY total_runs DESC, w.name ASC
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        Ok(rows
            .iter()
            .map(|r| {
                let succ: i64 = r.get("succeeded_runs");
                let fail: i64 = r.get("failed_runs");
                let denom = succ + fail;
                WorkflowMetricItem {
                    workflow_id: r.get("workflow_id"),
                    workflow_key: r.get("workflow_key"),
                    workflow_name: r.get("workflow_name"),
                    total_runs: r.get("total_runs"),
                    succeeded_runs: succ,
                    failed_runs: fail,
                    cancelled_runs: r.get("cancelled_runs"),
                    active_runs: r.get("active_runs"),
                    success_rate: if denom > 0 {
                        (succ as f64) / (denom as f64)
                    } else {
                        0.0
                    },
                    avg_duration_ms: r.get("avg_duration_ms"),
                    total_reworks: r.get("total_reworks"),
                    total_input_tokens: r.get("total_input_tokens"),
                    total_output_tokens: r.get("total_output_tokens"),
                    total_cost_usd: r.get("total_cost_usd"),
                }
            })
            .collect())
    }
}
