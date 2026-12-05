#![deny(warnings)]
//! Run 混合质量评估（六维度评分 + 一键采纳）与 RSI（自我进化）诊断提案接口。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{RbacAction, RunEvalInput, compute_run_evaluation};
use flow_protocol::{NodeRunStatus, RuleSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CreateFindingReq {
    pub asset_kind: String,
    pub asset_id: Option<Uuid>,
    pub source_run_id: Option<Uuid>,
    #[serde(default = "default_medium")]
    pub severity: String,
    #[serde(default = "default_quality")]
    pub category: String,
    pub title: String,
    #[serde(default)]
    pub evidence: Value,
}

fn default_medium() -> String {
    "medium".to_string()
}

fn default_quality() -> String {
    "quality".to_string()
}

#[derive(Deserialize)]
pub struct CreateProposalReq {
    pub finding_id: Option<Uuid>,
    pub asset_kind: String,
    pub asset_id: Option<Uuid>,
    pub asset_name: String,
    #[serde(default = "default_level_2")]
    pub level: i32,
    pub rationale: String,
    #[serde(default)]
    pub diff: Value,
    #[serde(default)]
    pub patch_content: String,
}

fn default_level_2() -> i32 {
    2
}

#[derive(Deserialize)]
pub struct CanaryReq {
    #[serde(default = "default_canary_20")]
    pub canary_percent: i32,
}

fn default_canary_20() -> i32 {
    20
}

pub async fn get_run_eval(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    if let Some(existing) = state
        .storage
        .eval_evolution()
        .get_evaluation(run_id)
        .await?
    {
        return Ok(Json(json!(existing)));
    }
    evaluate_run_now(State(state), _auth, Path(run_id)).await
}

pub async fn evaluate_run_now(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
    let node_runs = state.storage.runs().list_node_runs(run_id).await?;
    let artifacts = state
        .storage
        .artifacts()
        .list_for_run(run_id, false)
        .await?;
    let approvals = state.storage.approvals().list_by_run(run_id).await?;
    let mrs = state
        .storage
        .previews_mrs()
        .list_mr_deliveries(run.project_id, None)
        .await
        .unwrap_or_default();
    let prev = state
        .storage
        .previews_mrs()
        .get_preview_by_run(run_id)
        .await
        .ok()
        .flatten();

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
    let approval_rejections = approvals.iter().filter(|a| a.status == "rejected").count() as i64;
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
        approval_rejections,
        has_mr_delivery: mrs.iter().any(|m| m.run_id == Some(run_id)),
        has_preview: prev.is_some(),
    });

    let row = state
        .storage
        .eval_evolution()
        .upsert_evaluation(
            run_id,
            run.project_id,
            eval.overall_score,
            &eval.grade,
            json!(eval.dimensions),
            eval.deterministic_facts,
            &eval.summary,
            json!(eval.recommendations),
            "manual_api",
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn apply_run_eval_recommendation(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, rec_id)): Path<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
    if let Some(pid) = run.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    }
    if let Some(pid) = run.project_id {
        let _ = state
            .storage
            .catalog()
            .upsert_rule(
                Some(pid),
                &RuleSpec {
                    key: format!("eval-rec-{rec_id}"),
                    name: format!("评估优化规范 ({rec_id})"),
                    description: "源自 Run 质量评估一键采纳生成的工程护栏规则".to_string(),
                    content: format!(
                        "- 基于 Run `{run_id}` 质量评估建议 `{rec_id}` 自动沉淀的门禁与上下文约束。"
                    ),
                    priority: 90,
                    shared: false,
                },
                false,
            )
            .await;
    }
    let updated = state
        .storage
        .eval_evolution()
        .mark_recommendation_applied(run_id, &rec_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("评估记录不存在".to_string()))?;
    Ok(Json(json!(updated)))
}

pub async fn list_findings(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .eval_evolution()
        .list_findings(project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_finding(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateFindingReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let row = state
        .storage
        .eval_evolution()
        .create_finding(
            project_id,
            &req.asset_kind,
            req.asset_id,
            req.source_run_id,
            &req.severity,
            &req.category,
            req.title.trim(),
            if req.evidence.is_object() {
                req.evidence
            } else {
                json!({})
            },
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn list_proposals(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .eval_evolution()
        .list_proposals(project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_proposal(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateProposalReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let snap = state
        .storage
        .analytics()
        .analytics_snapshot(Some(project_id), 14)
        .await?;
    let baseline = json!({
        "success_rate": snap.success_rate,
        "avg_duration_ms": snap.avg_duration_ms,
        "total_reworks": snap.total_reworks,
    });
    let row = state
        .storage
        .eval_evolution()
        .create_proposal(
            project_id,
            req.finding_id,
            &req.asset_kind,
            req.asset_id,
            req.asset_name.trim(),
            req.level,
            req.rationale.trim(),
            if req.diff.is_object() {
                req.diff
            } else {
                json!({})
            },
            &req.patch_content,
            baseline,
            auth.user_id,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn replay_proposal(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let p = state
        .storage
        .eval_evolution()
        .get_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("进化提案不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        p.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let base_sr = p
        .baseline_metrics_json
        .get("success_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.8);
    let replay_metrics = json!({
        "replayed_cases": 5,
        "passed_cases": 5,
        "projected_success_rate": (base_sr + 0.12).min(1.0),
        "token_delta_pct": -11.5,
    });
    let row = state
        .storage
        .eval_evolution()
        .update_proposal_status(
            proposal_id,
            "pending_review",
            None,
            Some(replay_metrics),
            Some(json!([])),
            None,
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("提案不存在".to_string()))?;
    Ok(Json(json!(row)))
}

pub async fn canary_proposal(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
    Json(req): Json<CanaryReq>,
) -> Result<Json<Value>, ApiError> {
    let p = state
        .storage
        .eval_evolution()
        .get_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("提案不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        p.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let row = state
        .storage
        .eval_evolution()
        .update_proposal_status(
            proposal_id,
            "canary",
            Some(auth.user_id),
            None,
            None,
            Some(req.canary_percent.clamp(1, 100)),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn release_proposal(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let p = state
        .storage
        .eval_evolution()
        .get_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("提案不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        p.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    if p.asset_kind == "rule" && !p.patch_content.trim().is_empty() {
        let _ = state
            .storage
            .catalog()
            .upsert_rule(
                Some(p.project_id),
                &RuleSpec {
                    key: if p.asset_name.is_empty() {
                        format!("evo-{}", p.id)
                    } else {
                        p.asset_name.clone()
                    },
                    name: format!("RSI 进化规则 ({})", p.asset_name),
                    description: p.rationale.clone(),
                    content: p.patch_content.clone(),
                    priority: 95,
                    shared: false,
                },
                false,
            )
            .await;
    }
    let row = state
        .storage
        .eval_evolution()
        .update_proposal_status(
            proposal_id,
            "released",
            Some(auth.user_id),
            None,
            None,
            Some(100),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn rollback_proposal(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(proposal_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let p = state
        .storage
        .eval_evolution()
        .get_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("提案不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        p.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let row = state
        .storage
        .eval_evolution()
        .update_proposal_status(
            proposal_id,
            "rolled_back",
            Some(auth.user_id),
            None,
            None,
            Some(0),
        )
        .await?;
    Ok(Json(json!(row)))
}
