//! Run 精细控制与导出接口（长轮询等待、手动放行、单节点重试、指定节点重跑、直接审批/驳回、删除、日志导出与产物预览）。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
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

#[derive(Deserialize)]
pub struct LogsExportQuery {
    pub node_id: Option<String>,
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

    let input_json = if let Some(vals) = req.values.as_ref() {
        let schema: Vec<InputFieldSpec> =
            serde_json::from_value(pending.input_schema.clone()).unwrap_or_default();
        let validated =
            validate_and_normalize_inputs(&schema, vals).map_err(ApiError::BadRequest)?;
        Some(serde_json::json!(validated.values))
    } else {
        None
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

/// 导出格式化纯文本完整运行日志（`logs.txt`）。
pub async fn download_run_logs_txt(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<LogsExportQuery>,
) -> Result<Response, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let events = state
        .storage
        .runs()
        .list_events_filtered(run_id, q.node_id.as_deref(), None, 0, 5000)
        .await?;

    let mut out = String::new();
    let _ = writeln!(out, "# ZhuYe-Flow Run {run_id} ({})", run.status);
    let _ = writeln!(out, "# Created: {}\n", run.created_at.to_rfc3339());
    for ev in events {
        let node = ev.node_id.as_deref().unwrap_or("-");
        let stream_tag = ev.stream.as_deref().unwrap_or("-");
        let trunc_tag = if ev.truncated { " [TRUNCATED]" } else { "" };
        let body = ev
            .payload
            .get("line")
            .or_else(|| ev.payload.get("text"))
            .or_else(|| ev.payload.get("delta"))
            .or_else(|| ev.payload.get("stdout"))
            .or_else(|| ev.payload.get("stderr"))
            .or_else(|| ev.payload.get("reason"))
            .and_then(|v| v.as_str())
            .map_or_else(
                || serde_json::to_string(&ev.payload).unwrap_or_default(),
                ToString::to_string,
            );
        let _ = writeln!(
            out,
            "[{}] [{}] [{}] [{}]{trunc_tag} {}: {}",
            ev.created_at.to_rfc3339(),
            ev.category,
            node,
            stream_tag,
            ev.event_type,
            body
        );
    }

    let mut resp = Response::new(Body::from(out.into_bytes()));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        "text/plain; charset=utf-8".parse().unwrap(),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"run-{run_id}-logs.txt\"")
            .parse()
            .unwrap(),
    );
    Ok(resp)
}

/// 在线安全预览产物文件内容（带 inline disposition、Content-Type 与防 XSS CSP）。
pub async fn preview_artifact(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(artifact_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let row = state
        .storage
        .artifacts()
        .get_by_id(artifact_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("产物不存在".to_string()))?;
    load_authorized_run(&state, &auth, row.run_id, RbacAction::ReadProject).await?;
    let bytes = state
        .storage
        .blob_store()
        .read_uri(&row.storage_uri)
        .await?;

    let content_type = if row.relative_path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if row.relative_path.ends_with(".svg") {
        "image/svg+xml; charset=utf-8"
    } else if row.relative_path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if row.media_type.contains("charset") {
        row.media_type.as_str()
    } else if row.media_type.starts_with("text/") {
        "text/plain; charset=utf-8"
    } else {
        row.media_type.as_str()
    };

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = content_type.parse() {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    resp.headers_mut()
        .insert(header::CONTENT_DISPOSITION, "inline".parse().unwrap());
    resp.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    resp.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        "sandbox allow-same-origin; default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:;"
            .parse()
            .unwrap(),
    );
    Ok(resp)
}

/// 下载运行产物原始字节流。
pub async fn download_artifact(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(artifact_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let row = state
        .storage
        .artifacts()
        .get_by_id(artifact_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("产物不存在".to_string()))?;
    load_authorized_run(&state, &auth, row.run_id, RbacAction::ReadProject).await?;
    let bytes = state
        .storage
        .blob_store()
        .read_uri(&row.storage_uri)
        .await?;

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = row.media_type.parse() {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    Ok(resp)
}
