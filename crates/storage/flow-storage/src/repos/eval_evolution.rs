//! Run AI 质量评估、诊断发现与 RSI 自我进化提案仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Run 评估持久化行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEvaluationRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub project_id: Option<Uuid>,
    pub overall_score: f64,
    pub grade: String,
    pub dimensions_json: serde_json::Value,
    pub deterministic_facts_json: serde_json::Value,
    pub summary: String,
    pub recommendations_json: serde_json::Value,
    pub applied_recommendations_json: serde_json::Value,
    pub evaluated_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RunEvaluationRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            overall_score: r.get("overall_score"),
            grade: r.get("grade"),
            dimensions_json: r.get("dimensions_json"),
            deterministic_facts_json: r.get("deterministic_facts_json"),
            summary: r.get("summary"),
            recommendations_json: r.get("recommendations_json"),
            applied_recommendations_json: r.get("applied_recommendations_json"),
            evaluated_by: r.get("evaluated_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 资产诊断问题发现行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionFindingRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub asset_kind: String,
    pub asset_id: Option<Uuid>,
    pub source_run_id: Option<Uuid>,
    pub severity: String,
    pub category: String,
    pub title: String,
    pub evidence_json: serde_json::Value,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl EvolutionFindingRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            asset_kind: r.get("asset_kind"),
            asset_id: r.get("asset_id"),
            source_run_id: r.get("source_run_id"),
            severity: r.get("severity"),
            category: r.get("category"),
            title: r.get("title"),
            evidence_json: r.get("evidence_json"),
            status: r.get("status"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 资产进化提案行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionProposalRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub finding_id: Option<Uuid>,
    pub asset_kind: String,
    pub asset_id: Option<Uuid>,
    pub asset_name: String,
    pub level: i32,
    pub status: String,
    pub rationale: String,
    pub diff_json: serde_json::Value,
    pub patch_content: String,
    pub baseline_metrics_json: serde_json::Value,
    pub replay_metrics_json: serde_json::Value,
    pub replay_run_ids: serde_json::Value,
    pub canary_percent: i32,
    pub created_by: Option<Uuid>,
    pub approved_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl EvolutionProposalRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            finding_id: r.get("finding_id"),
            asset_kind: r.get("asset_kind"),
            asset_id: r.get("asset_id"),
            asset_name: r.get("asset_name"),
            level: r.get("level"),
            status: r.get("status"),
            rationale: r.get("rationale"),
            diff_json: r.get("diff_json"),
            patch_content: r.get("patch_content"),
            baseline_metrics_json: r.get("baseline_metrics_json"),
            replay_metrics_json: r.get("replay_metrics_json"),
            replay_run_ids: r.get("replay_run_ids"),
            canary_percent: r.get("canary_percent"),
            created_by: r.get("created_by"),
            approved_by: r.get("approved_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 评估与 RSI 进化仓储。
#[derive(Clone)]
pub struct EvalEvolutionRepo {
    pool: Pool,
}

impl EvalEvolutionRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_evaluation(
        &self,
        run_id: Uuid,
        project_id: Option<Uuid>,
        overall_score: f64,
        grade: &str,
        dimensions_json: serde_json::Value,
        deterministic_facts_json: serde_json::Value,
        summary: &str,
        recommendations_json: serde_json::Value,
        evaluated_by: &str,
    ) -> Result<RunEvaluationRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO run_evaluations (
                    id, run_id, project_id, overall_score, grade, dimensions_json,
                    deterministic_facts_json, summary, recommendations_json, evaluated_by
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                ON CONFLICT (run_id) DO UPDATE SET
                    overall_score = EXCLUDED.overall_score,
                    grade = EXCLUDED.grade,
                    dimensions_json = EXCLUDED.dimensions_json,
                    deterministic_facts_json = EXCLUDED.deterministic_facts_json,
                    summary = EXCLUDED.summary,
                    recommendations_json = EXCLUDED.recommendations_json,
                    evaluated_by = EXCLUDED.evaluated_by,
                    updated_at = NOW()
                RETURNING *
                "#,
                &[
                    &id,
                    &run_id,
                    &project_id,
                    &overall_score,
                    &grade,
                    &dimensions_json,
                    &deterministic_facts_json,
                    &summary,
                    &recommendations_json,
                    &evaluated_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunEvaluationRow::from_row(&r))
    }

    pub async fn get_evaluation(
        &self,
        run_id: Uuid,
    ) -> Result<Option<RunEvaluationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT * FROM run_evaluations WHERE run_id = $1",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunEvaluationRow::from_row))
    }

    pub async fn mark_recommendation_applied(
        &self,
        run_id: Uuid,
        rec_id: &str,
    ) -> Result<Option<RunEvaluationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE run_evaluations
                SET applied_recommendations_json = applied_recommendations_json || to_jsonb(ARRAY[$2::text]),
                    updated_at = NOW()
                WHERE run_id = $1
                RETURNING *
                "#,
                &[&run_id, &rec_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RunEvaluationRow::from_row))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_finding(
        &self,
        project_id: Uuid,
        asset_kind: &str,
        asset_id: Option<Uuid>,
        source_run_id: Option<Uuid>,
        severity: &str,
        category: &str,
        title: &str,
        evidence_json: serde_json::Value,
    ) -> Result<EvolutionFindingRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO evolution_findings (id, project_id, asset_kind, asset_id, source_run_id, severity, category, title, evidence_json)
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
                RETURNING *
                "#,
                &[&id, &project_id, &asset_kind, &asset_id, &source_run_id, &severity, &category, &title, &evidence_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(EvolutionFindingRow::from_row(&r))
    }

    pub async fn list_findings(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<EvolutionFindingRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM evolution_findings WHERE project_id = $1 ORDER BY created_at DESC LIMIT 100",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(EvolutionFindingRow::from_row).collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_proposal(
        &self,
        project_id: Uuid,
        finding_id: Option<Uuid>,
        asset_kind: &str,
        asset_id: Option<Uuid>,
        asset_name: &str,
        level: i32,
        rationale: &str,
        diff_json: serde_json::Value,
        patch_content: &str,
        baseline_metrics_json: serde_json::Value,
        created_by: Uuid,
    ) -> Result<EvolutionProposalRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO evolution_proposals (
                    id, project_id, finding_id, asset_kind, asset_id, asset_name, level,
                    status, rationale, diff_json, patch_content, baseline_metrics_json, created_by
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,'pending_review',$8,$9,$10,$11,$12)
                RETURNING *
                "#,
                &[
                    &id,
                    &project_id,
                    &finding_id,
                    &asset_kind,
                    &asset_id,
                    &asset_name,
                    &level.clamp(0, 3),
                    &rationale,
                    &diff_json,
                    &patch_content,
                    &baseline_metrics_json,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(EvolutionProposalRow::from_row(&r))
    }

    pub async fn list_proposals(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<EvolutionProposalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM evolution_proposals WHERE project_id = $1 ORDER BY created_at DESC LIMIT 100",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(EvolutionProposalRow::from_row).collect())
    }

    pub async fn get_proposal(
        &self,
        id: Uuid,
    ) -> Result<Option<EvolutionProposalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM evolution_proposals WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(EvolutionProposalRow::from_row))
    }

    pub async fn update_proposal_status(
        &self,
        id: Uuid,
        status: &str,
        approved_by: Option<Uuid>,
        replay_metrics: Option<serde_json::Value>,
        replay_run_ids: Option<serde_json::Value>,
        canary_percent: Option<i32>,
    ) -> Result<Option<EvolutionProposalRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE evolution_proposals
                SET status = $2,
                    approved_by = COALESCE($3, approved_by),
                    replay_metrics_json = COALESCE($4, replay_metrics_json),
                    replay_run_ids = COALESCE($5, replay_run_ids),
                    canary_percent = COALESCE($6, canary_percent),
                    updated_at = NOW()
                WHERE id = $1
                RETURNING *
                "#,
                &[
                    &id,
                    &status,
                    &approved_by,
                    &replay_metrics,
                    &replay_run_ids,
                    &canary_percent,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(EvolutionProposalRow::from_row))
    }
}
