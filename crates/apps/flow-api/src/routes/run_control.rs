//! Run 精细控制与导出接口（长轮询等待、手动放行、单节点重试、指定节点重跑、直接审批/驳回、删除、日志导出与产物预览）。

use std::collections::BTreeMap;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{
    RbacAction, compute_rework_reset_set, validate_and_normalize_inputs, validate_jump_target,
};
use flow_protocol::{FlowEvent, FlowEventCategory, InputFieldSpec, NodeKind, WorkflowSnapshot};
use flow_storage::EventBus;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
pub use crate::routes::run_exports::{
    LogsExportQuery, download_artifact, download_run_logs_txt, preview_artifact,
};
use crate::routes::runs::load_authorized_run;

#[derive(Deserialize)]
pub struct WaitRunQuery {
    pub timeout_secs: Option<u64>,
}

#[derive(Deserialize)]
pub struct NodeControlReq {
    pub node_id: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
}

#[derive(Deserialize)]
pub struct RerunFromReq {
    pub from_node_id: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
}

#[derive(Deserialize)]
pub struct RunApprovalReq {
    pub decision: Option<String>,
    pub feedback: Option<String>,
    pub reject_to: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub values: Option<BTreeMap<String, serde_json::Value>>,
}

/// 长轮询等待 Run 离开纯执行状态（达到终态或停在审批/暂停），单次最多等待 25 秒。
pub async fn wait_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<WaitRunQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let wait_secs = q.timeout_secs.unwrap_or(25).clamp(1, 25);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_secs);

    loop {
        let run = state
            .storage
            .runs()
            .get_by_id(run_id)
            .await?
            .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
        if matches!(
            run.status.as_str(),
            "succeeded" | "failed" | "cancelled" | "waiting_input" | "waiting_approval" | "paused"
        ) {
            return Ok(Json(serde_json::json!({
                "timed_out": false,
                "run": run,
            })));
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Ok(Json(serde_json::json!({
                "timed_out": true,
                "run": run,
            })));
        }
        tokio::time::sleep((deadline - now).min(Duration::from_millis(250))).await;
    }
}

/// 手动放行已失败的确定性任务节点（Task / Join）并唤醒调度器推进下游。
pub async fn pass_run_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<NodeControlReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    let target_node = snap
        .workflow
        .nodes
        .iter()
        .find(|n| n.id == req.node_id)
        .ok_or_else(|| ApiError::NotFound(format!("节点 `{}` 不存在", req.node_id)))?;
    if !matches!(target_node.kind, NodeKind::Task { .. } | NodeKind::Join) {
        return Err(ApiError::BadRequest(
            "仅 Task / Join 节点支持手动放行；Agent 节点请使用 retry 补充说明重跑".to_string(),
        ));
    }

    let mut reset_set = compute_rework_reset_set(&snap.workflow, &req.node_id);
    reset_set.remove(&req.node_id);
    let downstream: Vec<String> = reset_set.into_iter().collect();
    let reason = req
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("人工核验后手动放行");

    state
        .storage
        .runs()
        .pass_failed_node(run_id, &req.node_id, &downstream, reason)
        .await?;
    let _ = state.storage.event_bus().notify_run_queued().await;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            run.project_id,
            "run.node_passed",
            "run",
            &run_id.to_string(),
            serde_json::json!({ "node_id": req.node_id, "reason": reason }),
        )
        .await;

    Ok(Json(
        serde_json::json!({ "ok": true, "node_id": req.node_id }),
    ))
}

/// 原地重试指定失败/取消/完成节点（自动重置其下游子图并保留上游结果）。
pub async fn retry_run_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<NodeControlReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    if !snap.workflow.nodes.iter().any(|n| n.id == req.node_id) {
        return Err(ApiError::NotFound(format!("节点 `{}` 不存在", req.node_id)));
    }
    let reset_ids: Vec<String> = compute_rework_reset_set(&snap.workflow, &req.node_id)
        .into_iter()
        .collect();
    let fb = req.feedback.as_deref().or(req.reason.as_deref());

    let updated = state
        .storage
        .runs()
        .reset_subgraph_for_rerun(run_id, &req.node_id, &reset_ids, fb)
        .await?;
    let _ = state.storage.event_bus().notify_run_queued().await;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            run.project_id,
            "run.node_retried",
            "run",
            &run_id.to_string(),
            serde_json::json!({ "node_id": req.node_id, "reset_count": reset_ids.len() }),
        )
        .await;
    Ok(Json(serde_json::json!({ "ok": true, "run": updated })))
}

/// 从工作流内任意节点原地重跑（清空该节点及下游并复用已有的上游产物）。
pub async fn rerun_from_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<RerunFromReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    let target = match req.from_node_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(nid) => nid.to_string(),
        None => snap
            .workflow
            .nodes
            .first()
            .map(|n| n.id.clone())
            .ok_or_else(|| ApiError::BadRequest("工作流无可重跑节点".to_string()))?,
    };
    if !snap.workflow.nodes.iter().any(|n| n.id == target) {
        return Err(ApiError::NotFound(format!("节点 `{target}` 不存在")));
    }
    let reset_ids: Vec<String> = compute_rework_reset_set(&snap.workflow, &target)
        .into_iter()
        .collect();

    let updated = state
        .storage
        .runs()
        .reset_subgraph_for_rerun(run_id, &target, &reset_ids, req.feedback.as_deref())
        .await?;
    let _ = state.storage.event_bus().notify_run_queued().await;
    Ok(Json(serde_json::json!({ "ok": true, "run": updated })))
}

/// 直接按 `run_id` 对挂起中的审批节点提交批准或打回裁决。
pub async fn decide_run_approval(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    default_decision: &'static str,
    req: RunApprovalReq,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::DecideApproval).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    let pending = state
        .storage
        .approvals()
        .list_by_run(run_id)
        .await?
        .into_iter()
        .rfind(|a| {
            a.status == "pending" && req.node_id.as_deref().is_none_or(|nid| a.node_id == nid)
        })
        .ok_or_else(|| ApiError::Conflict("当前 Run 没有等待中的人工审批或输入关口".to_string()))?;

    let decision = req.decision.as_deref().unwrap_or(default_decision);
    let next_status = match decision {
        "approve" => "approved",
        "guide" => "guided",
        "reject" => "rejected",
        "submit" => "submitted",
        "continue" => "continued",
        "jump" => "jumped",
        other => return Err(ApiError::BadRequest(format!("不支持的审批决策 `{other}`"))),
    };

    if matches!(decision, "reject" | "jump")
        && let Some(target) = req
            .reject_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        validate_jump_target(&snap.workflow, &pending.node_id, target, false)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    }

    let schema: Vec<InputFieldSpec> =
        serde_json::from_value(pending.input_schema.clone()).unwrap_or_default();
    let input_json = if matches!(decision, "approve" | "submit" | "continue")
        && (!schema.is_empty() || req.values.is_some())
    {
        // 修复原因：即使未传 `values` 也必须针对必填 `input_schema` 执行校验，防空载荷绕过表单必填约束。
        let empty = BTreeMap::new();
        let vals = req.values.as_ref().unwrap_or(&empty);
        let validated =
            validate_and_normalize_inputs(&schema, vals).map_err(ApiError::BadRequest)?;
        Some(serde_json::json!(validated.values))
    } else {
        req.values.as_ref().map(|vals| serde_json::json!(vals))
    };

    let updated = state
        .storage
        .approvals()
        .resolve_interaction_with_lock(
            pending.id,
            pending.lock_version,
            next_status,
            decision,
            req.feedback.as_deref(),
            req.reject_to.as_deref(),
            input_json.as_ref(),
            auth.user_id,
        )
        .await?;
    state.storage.runs().requeue_run(run_id, None).await?;
    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            Some(updated.node_id.clone()),
            FlowEventCategory::Control,
            "approval.decided",
            serde_json::json!({
                "approval_id": updated.id,
                "decision": decision,
                "decided_by": auth.user_id,
            }),
        ))
        .await;
    let _ = state.storage.event_bus().notify_run_queued().await;
    Ok(Json(serde_json::json!(updated)))
}

pub async fn approve_run(
    State(state): State<AppState>,
    auth: AuthUser,
    path: Path<Uuid>,
    Json(req): Json<RunApprovalReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    decide_run_approval(State(state), auth, path, "approve", req).await
}

pub async fn reject_run(
    State(state): State<AppState>,
    auth: AuthUser,
    path: Path<Uuid>,
    Json(req): Json<RunApprovalReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    decide_run_approval(State(state), auth, path, "reject", req).await
}

/// 删除已处于终态的 Run 记录。
pub async fn delete_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    state.storage.runs().delete_terminal_run(run_id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}
