//! 反饥饿 Lease 认领决策漏斗、执行机能力位协商与 RSI 版本钉住/回放仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimDecisionRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub worker_id: String,
    pub claim_outcome: String,
    pub reason: String,
    pub detail_json: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvoReplayRow {
    pub id: Uuid,
    pub proposal_id: Uuid,
    pub source_run_id: Option<Uuid>,
    pub replay_run_id: Option<Uuid>,
    pub outcome: String,
    pub baseline_score: f64,
    pub replay_score: f64,
    pub metrics_json: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct ClaimEvoRepo {
    pool: Pool,
}

impl ClaimEvoRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 写入一条认领决策漏斗采样记录。
    pub async fn record_claim_decision(
        &self,
        project_id: Option<Uuid>,
        run_id: Option<Uuid>,
        worker_id: &str,
        claim_outcome: &str,
        reason: &str,
        detail_json: &Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        client
            .execute(
                r#"
                INSERT INTO run_claim_decisions (
                    id, project_id, run_id, worker_id, claim_outcome, reason, detail_json
                ) VALUES ($1,$2,$3,$4,$5,$6,$7)
                "#,
                &[
                    &id,
                    &project_id,
                    &run_id,
                    &worker_id,
                    &claim_outcome,
                    &reason,
                    detail_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 按 `(claim_outcome, reason)` 聚合最近认领决策漏斗计数。
    pub async fn summarize_claim_funnel(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<(String, String, i64)>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT claim_outcome, reason, COUNT(*)::BIGINT
                FROM run_claim_decisions
                WHERE ($1::UUID IS NULL OR project_id = $1)
                  AND created_at >= NOW() - INTERVAL '24 hours'
                GROUP BY claim_outcome, reason
                ORDER BY 3 DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect())
    }

    /// 更新远程执行机显式能力位列表。
    pub async fn update_runner_capabilities(
        &self,
        runner_id: Uuid,
        flags: &[String],
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let json = serde_json::to_value(flags).unwrap_or_else(|_| serde_json::json!([]));
        client
            .execute(
                "UPDATE runners SET capability_flags_json = $2, updated_at = NOW() WHERE id = $1",
                &[&runner_id, &json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 记录一次 Run 锁定的资产版本指纹（Role / Rule / Workflow）。
    pub async fn pin_run_asset(
        &self,
        run_id: Uuid,
        asset_kind: &str,
        asset_key: &str,
        pinned_revision: i32,
        fingerprint: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO run_asset_pins (run_id, asset_kind, asset_key, pinned_revision, fingerprint)
                VALUES ($1,$2,$3,$4,$5)
                ON CONFLICT (run_id, asset_kind, asset_key) DO UPDATE SET
                    pinned_revision = EXCLUDED.pinned_revision,
                    fingerprint = EXCLUDED.fingerprint
                "#,
                &[&run_id, &asset_kind, &asset_key, &pinned_revision, &fingerprint],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 追加一条 RSI 进化回放对比样本。
    #[allow(clippy::too_many_arguments)]
    pub async fn record_evo_replay(
        &self,
        proposal_id: Uuid,
        source_run_id: Option<Uuid>,
        replay_run_id: Option<Uuid>,
        outcome: &str,
        baseline_score: f64,
        replay_score: f64,
        metrics_json: &Value,
    ) -> Result<EvoReplayRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let r = client
            .query_one(
                r#"
                INSERT INTO evo_replays (
                    id, proposal_id, source_run_id, replay_run_id,
                    outcome, baseline_score, replay_score, metrics_json
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                RETURNING id, proposal_id, source_run_id, replay_run_id,
                          outcome, baseline_score, replay_score, metrics_json, created_at
                "#,
                &[
                    &id,
                    &proposal_id,
                    &source_run_id,
                    &replay_run_id,
                    &outcome,
                    &baseline_score,
                    &replay_score,
                    metrics_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(EvoReplayRow {
            id: r.get(0),
            proposal_id: r.get(1),
            source_run_id: r.get(2),
            replay_run_id: r.get(3),
            outcome: r.get(4),
            baseline_score: r.get(5),
            replay_score: r.get(6),
            metrics_json: r.get(7),
            created_at: r.get(8),
        })
    }

    /// 列出某进化提案的全部回放记录。
    pub async fn list_evo_replays(
        &self,
        proposal_id: Uuid,
    ) -> Result<Vec<EvoReplayRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, proposal_id, source_run_id, replay_run_id,
                       outcome, baseline_score, replay_score, metrics_json, created_at
                FROM evo_replays
                WHERE proposal_id = $1
                ORDER BY created_at DESC
                "#,
                &[&proposal_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| EvoReplayRow {
                id: r.get(0),
                proposal_id: r.get(1),
                source_run_id: r.get(2),
                replay_run_id: r.get(3),
                outcome: r.get(4),
                baseline_score: r.get(5),
                replay_score: r.get(6),
                metrics_json: r.get(7),
                created_at: r.get(8),
            })
            .collect())
    }
}
