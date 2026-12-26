#![deny(warnings)]
//! P2-1 / P2-4 控制面接口：检查点分叉/A-B 对比、认领漏斗、执行机能力位与 Beta-Binomial 进化归因。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{PosteriorSample, RbacAction, compute_beta_binomial_score};
use flow_protocol::RunKind;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_platform_admin;
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

#[derive(Deserialize)]
pub struct ForkRunReq {
    pub at_node_id: String,
    #[serde(default)]
    pub inputs_override: Value,
    #[serde(default)]
    pub reason: String,
}

#[derive(Deserialize)]
pub struct ClaimFunnelQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct UpdateCapsReq {
    pub capability_flags: Vec<String>,
}

#[derive(Deserialize)]
pub struct RecordReplayReq {
    pub source_run_id: Option<Uuid>,
    pub replay_run_id: Option<Uuid>,
    pub outcome: String,
    pub baseline_score: f64,
    pub replay_score: f64,
    #[serde(default)]
    pub metrics_json: Value,
}

#[derive(Deserialize)]
pub struct PosteriorReq {
    pub samples: Vec<PosteriorSampleInput>,
    pub half_life_days: Option<f64>,
}

#[derive(Deserialize)]
pub struct PosteriorSampleInput {
    pub age_days: f64,
    pub succeeded: bool,
    #[serde(default)]
    pub reworked: bool,
}

pub async fn list_run_checkpoints(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
    if let Some(pid) = run.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let checkpoints = state.storage.debug_pins().list_checkpoints(run_id).await?;
    let forks = state.storage.debug_pins().list_forks(run_id).await?;
    Ok(Json(json!({ "checkpoints": checkpoints, "forks": forks })))
}

/// 从源 Run 指定节点非破坏式分叉创建新分支 Run（保留原失败现场）。
pub async fn fork_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(source_run_id): Path<Uuid>,
    Json(req): Json<ForkRunReq>,
) -> Result<Json<Value>, ApiError> {
    let src = state
        .storage
        .runs()
        .get_by_id(source_run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("源 Run 不存在".to_string()))?;
    if let Some(pid) = src.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::TriggerAndOperateRun).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let mut inputs = src.inputs.clone();
    if let (Some(dst), Some(patch)) = (inputs.as_object_mut(), req.inputs_override.as_object()) {
        for (k, v) in patch {
            dst.insert(k.clone(), v.clone());
        }
    }
    let forked = start_workflow_run_internal(
        &state,
        &auth,
        src.workflow_id,
        TriggerRunReq {
            inputs,
            skip_preflight: true,
            repository_id: src.repository_id,
            base_branch: src.base_branch.clone(),
            work_branch: None,
            issue_id: src.issue_id,
            sandbox_overrides: None,
        },
    )
    .await?;
    state
        .storage
        .debug_pins()
        .mark_run_lineage(
            forked.id,
            RunKind::ForkReplay.as_str(),
            Some(source_run_id),
            Some(&req.at_node_id),
            None,
        )
        .await?;
    let _ = state
        .storage
        .debug_pins()
        .append_checkpoint(
            forked.id,
            None,
            0,
            "fork",
            Some(&req.at_node_id),
            "fork_seed",
            &json!({}),
            &json!({ "source_run_id": source_run_id, "reason": req.reason }),
        )
        .await;
    Ok(Json(
        json!({ "run": forked, "fork_from_run_id": source_run_id, "at_node_id": req.at_node_id }),
    ))
}

/// 对比两次 Run 的状态、Token 用量与评估得分（用于 Fork A/B 对比视图）。
pub async fn compare_runs(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_a_id, run_b_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    let a = state
        .storage
        .runs()
        .get_by_id(run_a_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run A 不存在".to_string()))?;
    let b = state
        .storage
        .runs()
        .get_by_id(run_b_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run B 不存在".to_string()))?;
    if let Some(pid) = a.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    if let Some(pid) = b.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let eval_a = state
        .storage
        .eval_evolution()
        .get_evaluation(run_a_id)
        .await?;
    let eval_b = state
        .storage
        .eval_evolution()
        .get_evaluation(run_b_id)
        .await?;
    Ok(Json(json!({
        "run_a": { "id": a.id, "status": a.status, "usage": a.usage_totals, "eval_score": eval_a.map(|e| e.overall_score) },
        "run_b": { "id": b.id, "status": b.status, "usage": b.usage_totals, "eval_score": eval_b.map(|e| e.overall_score) },
    })))
}

pub async fn get_claim_funnel(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ClaimFunnelQuery>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let rows = state
        .storage
        .claim_evo()
        .summarize_claim_funnel(q.project_id)
        .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(outcome, reason, count)| json!({ "claim_outcome": outcome, "reason": reason, "count": count }))
        .collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn update_runner_capabilities(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(runner_id): Path<Uuid>,
    Json(req): Json<UpdateCapsReq>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    state
        .storage
        .claim_evo()
        .update_runner_capabilities(runner_id, &req.capability_flags)
        .await?;
    Ok(Json(
        json!({ "runner_id": runner_id, "capability_flags": req.capability_flags }),
    ))
}

pub async fn list_evo_replays(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    let items = state
        .storage
        .claim_evo()
        .list_evo_replays(proposal_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn record_evo_replay(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
    Json(req): Json<RecordReplayReq>,
) -> Result<Json<Value>, ApiError> {
    require_platform_admin(&auth)?;
    if !matches!(
        req.outcome.as_str(),
        "improved" | "neutral" | "regressed" | "failed"
    ) {
        return Err(ApiError::BadRequest("outcome 不合法".to_string()));
    }
    let row = state
        .storage
        .claim_evo()
        .record_evo_replay(
            proposal_id,
            req.source_run_id,
            req.replay_run_id,
            &req.outcome,
            req.baseline_score,
            req.replay_score,
            &req.metrics_json,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn compute_posterior(
    _auth: AuthUser,
    Json(req): Json<PosteriorReq>,
) -> Result<Json<Value>, ApiError> {
    let samples: Vec<PosteriorSample> = req
        .samples
        .into_iter()
        .map(|s| PosteriorSample {
            age_days: s.age_days,
            succeeded: s.succeeded,
            reworked: s.reworked,
        })
        .collect();
    let score = compute_beta_binomial_score(&samples, req.half_life_days.unwrap_or(7.0));
    Ok(Json(json!(score)))
}
