//! RSI 进化提案真实回放评估闭环（基于历史源 Run 确定性六维评估与 Beta-Binomial 后验打分）。

use axum::Json;
use flow_domain::{
    PosteriorSample, RbacAction, RunEvalInput, compute_beta_binomial_score, compute_run_evaluation,
};
use flow_protocol::NodeRunStatus;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

/// 执行进化提案确定性回放：优先读取 `baseline_metrics_json.source_run_id` 或项目最新 Run 复算六维得分并落库 `evo_replays`。
pub async fn execute_proposal_replay(
    state: &AppState,
    auth: &AuthUser,
    proposal_id: Uuid,
) -> Result<Json<Value>, ApiError> {
    let p = state
        .storage
        .eval_evolution()
        .get_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("进化提案不存在".to_string()))?;
    require_project_permission(
        state,
        auth,
        p.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;

    let baseline_score = p
        .baseline_metrics_json
        .get("overall_score")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);

    // 定位待回放评估的源 Run（优先关联诊断 finding 的 source_run_id，否则取项目最近一次 Run）。
    let mut source_run_id = p
        .baseline_metrics_json
        .get("source_run_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    if source_run_id.is_none()
        && let Ok(runs) = state
            .storage
            .runs()
            .list_for_project(Some(p.project_id), 1)
            .await
        && let Some(first) = runs.first()
    {
        source_run_id = Some(first.id);
    }

    let (replay_score, metrics_json) = if let Some(rid) = source_run_id {
        if let Some(run) = state.storage.runs().get_by_id(rid).await? {
            let node_runs = state.storage.runs().list_node_runs(rid).await?;
            let artifacts = state.storage.artifacts().list_for_run(rid, false).await?;
            let approvals = state.storage.approvals().list_by_run(rid).await?;
            let duration_ms = match (run.started_at, run.finished_at) {
                (Some(s), Some(e)) => (e - s).num_milliseconds().max(0),
                _ => 0,
            };
            let failed_nodes = node_runs
                .iter()
                .filter(|n| n.status == NodeRunStatus::Failed.as_str())
                .count() as i64;
            let rework_count = node_runs
                .iter()
                .filter(|n| n.status == NodeRunStatus::Reworked.as_str())
                .count() as i64;
            let retry_attempts: i64 = node_runs
                .iter()
                .map(|n| (n.attempt - 1).max(0) as i64)
                .sum();
            let in_t = run
                .usage_totals
                .get("input_tokens")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let out_t = run
                .usage_totals
                .get("output_tokens")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let cost_usd = run
                .usage_totals
                .get("cost_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let eval = compute_run_evaluation(&RunEvalInput {
                status: run.status.clone(),
                duration_ms,
                total_nodes: node_runs.len() as i64,
                failed_nodes,
                retry_attempts,
                rework_count,
                total_tokens: in_t + out_t,
                cost_usd,
                artifact_count: artifacts.len() as i64,
                approval_rejections: approvals.iter().filter(|a| a.status == "rejected").count()
                    as i64,
                has_mr_delivery: false,
                has_preview: false,
            });
            (
                eval.overall_score,
                json!({
                    "mode": "deterministic_reeval",
                    "source_run_id": rid,
                    "grade": eval.grade,
                    "dimensions": eval.dimensions,
                }),
            )
        } else {
            (baseline_score, json!({ "mode": "no_source_run_found" }))
        }
    } else {
        (baseline_score, json!({ "mode": "empty_project_history" }))
    };

    let delta = replay_score - baseline_score;
    let outcome = if delta > 0.01 {
        "improved"
    } else if delta < -0.01 {
        "regressed"
    } else {
        "neutral"
    };

    let replay_row = state
        .storage
        .claim_evo()
        .record_evo_replay(
            proposal_id,
            source_run_id,
            None,
            outcome,
            baseline_score,
            replay_score,
            &metrics_json,
        )
        .await?;

    let all_replays = state
        .storage
        .claim_evo()
        .list_evo_replays(proposal_id)
        .await
        .unwrap_or_default();
    let samples: Vec<PosteriorSample> = all_replays
        .iter()
        .map(|r| PosteriorSample {
            age_days: 0.0,
            succeeded: matches!(r.outcome.as_str(), "improved" | "neutral"),
            reworked: r.outcome == "regressed",
        })
        .collect();
    let posterior = compute_beta_binomial_score(&samples, 7.0);

    Ok(Json(json!({
        "proposal_id": proposal_id,
        "replay": replay_row,
        "outcome": outcome,
        "baseline_score": baseline_score,
        "replay_score": replay_score,
        "posterior": posterior,
    })))
}
