#![deny(warnings)]
//! P2-1 / P2-4 控制面接口：检查点分叉/A-B 对比、认领漏斗、执行机能力位与 Beta-Binomial 进化归因。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{PosteriorSample, RbacAction, compute_beta_binomial_score};
use flow_protocol::RunKind;
use flow_storage::EventBus;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_platform_admin;
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ForkRunReq {
    pub at_node_id: String,
    #[serde(default)]
    pub inputs_override: Value,
    #[serde(default)]
    pub output_overrides: std::collections::BTreeMap<String, Value>,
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

/// 从源 Run 指定节点非破坏式分叉创建新分支 Run（保留原失败现场并水合已成功祖先节点快照）。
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
    crate::auth_policy::enforce_user_write_rate_limit("run_fork", auth.user_id)?;
    let snap: flow_protocol::WorkflowSnapshot =
        serde_json::from_value(src.workflow_snapshot.clone())
            .map_err(|e| ApiError::Internal(format!("源 Run 快照解析失败: {e}")))?;
    if !snap.workflow.nodes.iter().any(|n| n.id == req.at_node_id) {
        return Err(ApiError::BadRequest(format!(
            "分叉节点 `{}` 不存在于源 Run 快照中",
            req.at_node_id
        )));
    }
    let mut inputs = src.inputs.clone();
    if let (Some(dst), Some(patch)) = (inputs.as_object_mut(), req.inputs_override.as_object()) {
        for (k, v) in patch {
            dst.insert(k.clone(), v.clone());
        }
    }
    let mut vars = src.variables.clone();
    if let Some(obj) = vars.as_object_mut() {
        obj.insert("__fork_source_run_id__".to_string(), json!(source_run_id));
        obj.insert("__fork_at_node_id__".to_string(), json!(req.at_node_id));
        if let Some(patch) = req.inputs_override.as_object() {
            for (k, v) in patch {
                obj.insert(k.clone(), v.clone());
            }
        }
    }
    // 冻结源 Run 当时的快照与变量（避免读取工作流最新修订导致分叉漂移）。
    let forked = state
        .storage
        .runs()
        .create_run(
            src.project_id,
            src.workflow_id,
            src.workflow_revision,
            Some(source_run_id),
            Some(auth.user_id),
            src.workflow_snapshot.clone(),
            inputs,
            vars.clone(),
        )
        .await?;
    if src.repository_id.is_some() || src.base_branch.is_some() || src.work_branch.is_some() {
        state
            .storage
            .runs()
            .set_git_context(
                forked.id,
                src.repository_id,
                src.base_branch.as_deref(),
                None,
                None,
            )
            .await?;
    }
    if let Some(iid) = src.issue_id {
        state.storage.runs().set_issue_id(forked.id, iid).await?;
    }
    // 克隆分叉点上游已完成的 node_runs（排除目标节点及其下游重置集），并允许按节点覆盖输出。
    let reset_set = flow_domain::compute_jump_impact(&snap.workflow, &req.at_node_id);
    let src_nodes = state.storage.runs().list_node_runs(source_run_id).await?;
    let mut latest_by_node: std::collections::BTreeMap<String, _> =
        std::collections::BTreeMap::new();
    for nr in src_nodes {
        latest_by_node.insert(nr.node_id.clone(), nr);
    }
    let mut reused_nodes = Vec::new();
    let mut completed_hashes = serde_json::Map::new();
    for (nid, nr) in latest_by_node {
        if reset_set.contains(&nid) || nr.is_finally || nr.status != "succeeded" {
            continue;
        }
        let outputs = req
            .output_overrides
            .get(&nid)
            .cloned()
            .unwrap_or(nr.outputs);
        state
            .storage
            .runs()
            .upsert_node_run(
                forked.id,
                &nid,
                nr.attempt.max(1),
                nr.rework_count,
                flow_protocol::NodeRunStatus::Succeeded,
                false,
                nr.phase.as_deref(),
                nr.interaction_phase.as_deref(),
                nr.git_head_sha.as_deref(),
                &outputs,
                nr.gate_result.as_ref(),
                nr.route_decision.as_ref(),
                &nr.usage,
                None,
                nr.started_at,
                nr.finished_at,
            )
            .await?;
        let out_hash = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(serde_json::to_vec(&outputs).unwrap_or_default());
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        completed_hashes.insert(nid.clone(), json!(out_hash));
        reused_nodes.push(nid);
    }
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
    let vars_map: std::collections::BTreeMap<String, Value> = vars
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let vars_hash = flow_domain::hash_checkpoint_state(&vars_map);
    let vars_bytes = serde_json::to_vec(&vars)
        .map_err(|e| ApiError::Internal(format!("分叉变量序列化失败: {e}")))?;
    let blob_rel = format!("checkpoints/{vars_hash}.json");
    let (blob_uri, _) = state
        .storage
        .blob_store()
        .put_bytes(forked.id, &blob_rel, &vars_bytes)
        .await
        .map_err(|e| ApiError::Internal(format!("分叉状态快照落盘失败: {e}")))?;
    state
        .storage
        .debug_pins()
        .upsert_state_blob(&vars_hash, &blob_uri, vars_bytes.len() as i64)
        .await?;
    state
        .storage
        .debug_pins()
        .append_checkpoint(
            forked.id,
            None,
            0,
            "fork",
            Some(&req.at_node_id),
            &vars_hash,
            &Value::Object(completed_hashes),
            &json!({
                "source_run_id": source_run_id,
                "reason": req.reason,
                "reused_nodes": reused_nodes,
                "is_replaying": true,
            }),
        )
        .await?;
    let _ = state
        .storage
        .event_bus()
        .publish(&flow_protocol::FlowEvent::new(
            source_run_id,
            Some(req.at_node_id.clone()),
            flow_protocol::FlowEventCategory::Control,
            "run.forked",
            json!({
                "forked_run_id": forked.id,
                "at_node_id": req.at_node_id,
                "reused_nodes": reused_nodes,
                "by": auth.user_id,
            }),
        ))
        .await;
    let _ = state
        .storage
        .event_bus()
        .publish(&flow_protocol::FlowEvent::new(
            forked.id,
            Some(req.at_node_id.clone()),
            flow_protocol::FlowEventCategory::Lifecycle,
            "run.forked",
            json!({
                "source_run_id": source_run_id,
                "at_node_id": req.at_node_id,
                "reused_nodes": reused_nodes,
                "is_replaying": true,
            }),
        ))
        .await;
    if let Err(err) = state.storage.event_bus().notify_run_queued().await {
        tracing::warn!(run_id = %forked.id, error = %err, "分叉 Run 广播 run_queued 失败");
    }
    if let Some(pid) = src.project_id {
        crate::routes::project_events::emit_project_event(
            &state,
            pid,
            "run.forked",
            Some(forked.id.to_string()),
            json!({ "source_run_id": source_run_id, "at_node_id": req.at_node_id, "reused_nodes": reused_nodes }),
        )
        .await;
    }
    Ok(Json(json!({
        "run": forked,
        "fork_from_run_id": source_run_id,
        "at_node_id": req.at_node_id,
        "reused_nodes": reused_nodes,
    })))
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
    if !req.baseline_score.is_finite() || !req.replay_score.is_finite() {
        return Err(ApiError::BadRequest("评估分数必须为有限浮点数".to_string()));
    }
    if let Some(srid) = req.source_run_id
        && state.storage.runs().get_by_id(srid).await?.is_none()
    {
        return Err(ApiError::NotFound("source_run_id 不存在".to_string()));
    }
    if let Some(rrid) = req.replay_run_id
        && state.storage.runs().get_by_id(rrid).await?.is_none()
    {
        return Err(ApiError::NotFound("replay_run_id 不存在".to_string()));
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
    if req.samples.len() > 5_000 {
        return Err(ApiError::BadRequest(
            "samples 数量不得超过 5000 条".to_string(),
        ));
    }
    if req
        .half_life_days
        .is_some_and(|d| !d.is_finite() || d <= 0.0)
    {
        return Err(ApiError::BadRequest(
            "half_life_days 必须为正有限数值".to_string(),
        ));
    }
    if req
        .samples
        .iter()
        .any(|s| !s.age_days.is_finite() || s.age_days < 0.0)
    {
        return Err(ApiError::BadRequest(
            "sample age_days 必须为非负有限数值".to_string(),
        ));
    }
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
