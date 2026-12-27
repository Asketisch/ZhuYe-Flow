#![deny(warnings)]
//! Run 触发、暂停/恢复/取消/重跑、SSE 实时事件流与产物下载接口。

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use flow_domain::RbacAction;
use flow_protocol::{FlowEvent, FlowEventCategory, PauseMode, SandboxStatus};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct TriggerRunReq {
    #[serde(default)]
    pub inputs: serde_json::Value,
    #[serde(default)]
    pub skip_preflight: bool,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub work_branch: Option<String>,
    pub issue_id: Option<Uuid>,
    #[serde(default)]
    pub sandbox_overrides: Option<flow_protocol::SandboxOverridePatch>,
}

#[derive(Deserialize)]
pub struct ListRunsQuery {
    pub project_id: Option<Uuid>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct EventsQuery {
    pub after_seq: Option<i64>,
    pub node_id: Option<String>,
    pub category: Option<String>,
    pub limit: Option<i64>,
    pub format: Option<String>,
}

pub(crate) async fn start_workflow_run_internal(
    state: &AppState,
    auth: &AuthUser,
    workflow_id: Uuid,
    req: TriggerRunReq,
) -> Result<flow_storage::RunRow, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;

    if let Some(pid) = wf.project_id {
        require_project_permission(state, auth, pid, RbacAction::TriggerAndOperateRun).await?;
    } else {
        crate::authz::require_platform_admin(auth)?;
    }
    if req.skip_preflight {
        if let Some(pid) = wf.project_id {
            require_project_permission(state, auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await
                .map_err(|_| {
                    ApiError::Forbidden("仅项目 Maintainer 或管理员可跳过预检".to_string())
                })?;
        } else {
            crate::authz::require_platform_admin(auth)?;
        }
    }
    if let Some(rid) = req.repository_id {
        let repo = state
            .storage
            .repositories()
            .get_by_id(rid)
            .await?
            .ok_or_else(|| ApiError::BadRequest("指定的代码仓库不存在".to_string()))?;
        if wf.project_id.is_some() && Some(repo.project_id) != wf.project_id {
            return Err(ApiError::Forbidden(
                "代码仓库不属于当前工作流所在项目".to_string(),
            ));
        }
    }
    if let Some(iid) = req.issue_id {
        let issue = state
            .storage
            .issues()
            .get_by_id(iid)
            .await?
            .ok_or_else(|| ApiError::BadRequest("关联的 Issue 不存在".to_string()))?;
        if wf.project_id.is_some() && Some(issue.project_id) != wf.project_id {
            return Err(ApiError::Forbidden(
                "关联的 Issue 不属于当前工作流所在项目".to_string(),
            ));
        }
    }
    if let Some(ref patch) = req.sandbox_overrides {
        let base_spec: flow_protocol::SandboxSpec = serde_json::from_value(
            wf.resolved_ir
                .get("sandbox")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({})),
        )
        .unwrap_or_default();
        flow_domain::validate_sandbox_override(&base_spec, patch, false)
            .map_err(ApiError::BadRequest)?;
    }

    // 冻结/预检/分支校验/落库/广播/审计的唯一实现在 flow_storage::run_launch。
    let run = flow_storage::run_launch::launch_run(
        &state.storage,
        flow_storage::run_launch::LaunchRequest {
            workflow: wf,
            inputs: req.inputs,
            variables: serde_json::json!({}),
            parent_run_id: None,
            triggered_by: Some(auth.user_id),
            preflight_user: if req.skip_preflight {
                None
            } else {
                Some(auth.user_id)
            },
            available_harnesses: Some(flow_protocol::supported_harness_keys()),
            repository_id: req.repository_id,
            base_branch: req.base_branch,
            work_branch: req.work_branch,
            issue_id: req.issue_id,
            sandbox_overrides: req
                .sandbox_overrides
                .and_then(|p| serde_json::to_value(p).ok()),
        },
    )
    .await?;
    Ok(run)
}

pub async fn trigger_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workflow_id): Path<Uuid>,
    Json(req): Json<TriggerRunReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = start_workflow_run_internal(&state, &auth, workflow_id, req).await?;
    Ok(Json(serde_json::json!(run)))
}

pub async fn list_runs(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListRunsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    // 若使用项目限定 PAT，则强制锁定到绑定项目，防止未传 project_id 时跨项目枚举。
    let effective_pid = match (auth.token_project_id, q.project_id) {
        (Some(bound), Some(req_pid)) if bound != req_pid => {
            return Err(ApiError::Forbidden(
                "当前 Token 仅绑定至指定项目".to_string(),
            ));
        }
        (Some(bound), _) => Some(bound),
        (None, req_pid) => req_pid,
    };
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
        let items = state
            .storage
            .runs()
            .list_for_project(Some(pid), limit)
            .await?;
        return Ok(Json(serde_json::json!({ "items": items })));
    }
    if crate::authz::require_platform_admin(&auth).is_ok() {
        let items = state.storage.runs().list_for_project(None, limit).await?;
        return Ok(Json(serde_json::json!({ "items": items })));
    }
    let projects = state
        .storage
        .projects()
        .list_for_user(auth.user_id, false)
        .await?;
    let ids: Vec<Uuid> = projects.into_iter().map(|p| p.id).collect();
    let items = state.storage.runs().list_for_projects(&ids, limit).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub(crate) async fn load_authorized_run(
    state: &AppState,
    auth: &AuthUser,
    run_id: Uuid,
    action: RbacAction,
) -> Result<flow_storage::RunRow, ApiError> {
    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Run 不存在".to_string()))?;
    if let Some(pid) = run.project_id {
        require_project_permission(state, auth, pid, action).await?;
    } else {
        crate::authz::require_platform_admin(auth)?;
    }
    Ok(run)
}

pub async fn get_run_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let node_runs = state.storage.runs().list_node_runs(run_id).await?;
    let artifacts = state.storage.artifacts().list_for_run(run_id, true).await?;
    let approvals = state.storage.approvals().list_by_run(run_id).await?;
    let sandbox = state.storage.sandboxes().get_for_run(run_id).await?;
    let repository = match run.repository_id {
        Some(rid) => state.storage.repositories().get_by_id(rid).await?,
        None => None,
    };
    Ok(Json(serde_json::json!({
        "run": run,
        "node_runs": node_runs,
        "artifacts": artifacts,
        "approvals": approvals,
        "sandbox": sandbox,
        "repository": repository,
    })))
}

#[derive(Deserialize, Default)]
pub struct PauseRunReq {
    #[serde(default)]
    pub mode: PauseMode,
}

#[derive(Deserialize, Default)]
pub struct ResumeRunReq {
    #[serde(default)]
    pub variables_patch: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
}

pub async fn pause_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let req: PauseRunReq = if body.is_empty() {
        PauseRunReq::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("暂停请求参数无效: {e}")))?
    };
    state
        .storage
        .runs()
        .request_pause_with_mode(run_id, true, req.mode)
        .await?;
    Ok(Json(
        serde_json::json!({ "ok": true, "action": "pause", "mode": req.mode.as_str() }),
    ))
}

pub async fn resume_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let req: ResumeRunReq = if body.is_empty() {
        ResumeRunReq::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("恢复请求参数无效: {e}")))?
    };
    crate::authz::reject_reserved_variable_keys(req.variables_patch.as_ref())?;
    let updated = state
        .storage
        .runs()
        .resume_with_patch(
            run_id,
            req.variables_patch.as_ref(),
            req.feedback.as_deref(),
            req.node_id.as_deref(),
            Some(auth.user_id),
        )
        .await?;
    let _ = state.storage.event_bus().notify_run_queued().await;
    Ok(Json(
        serde_json::json!({ "ok": true, "action": "resume", "run": updated }),
    ))
}

pub async fn cancel_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use flow_storage::EventBus;
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let cancelled_idle = state
        .storage
        .runs()
        .cancel_idle_or_waiting_run(run_id)
        .await?;
    if !cancelled_idle {
        state.storage.runs().request_cancel(run_id).await?;
    } else {
        if let Some(sbx_id) = run.sandbox_id
            && let Some(sbx) = state.storage.sandboxes().get_by_id(sbx_id).await?
            && sbx.mode == "ephemeral"
        {
            let _ = state
                .storage
                .sandboxes()
                .request_status(sbx_id, SandboxStatus::DestroyRequested)
                .await;
            let _ = state.storage.event_bus().notify_sandbox_ops().await;
        }
        let _ = state
            .storage
            .event_bus()
            .publish(&FlowEvent::new(
                run_id,
                None,
                FlowEventCategory::Lifecycle,
                "run.cancelled",
                serde_json::json!({ "by": auth.user_id }),
            ))
            .await;
    }
    Ok(Json(serde_json::json!({ "ok": true, "action": "cancel" })))
}

pub async fn rerun_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let prev = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let next = state
        .storage
        .runs()
        .create_run(
            prev.project_id,
            prev.workflow_id,
            prev.workflow_revision,
            prev.parent_run_id,
            Some(auth.user_id),
            prev.workflow_snapshot,
            prev.inputs,
            serde_json::json!({}),
        )
        .await?;
    if prev.repository_id.is_some() || prev.base_branch.is_some() || prev.work_branch.is_some() {
        state
            .storage
            .runs()
            .set_git_context(
                next.id,
                prev.repository_id,
                prev.base_branch.as_deref(),
                prev.work_branch.as_deref(),
                None,
            )
            .await?;
    }
    if let Some(iid) = prev.issue_id {
        state.storage.runs().set_issue_id(next.id, iid).await?;
    }
    if let Some(sid) = prev.sandbox_id
        && let Ok(Some(sbx)) = state.storage.sandboxes().get_by_id(sid).await
        && sbx.mode == "persistent"
        && sbx.status != "destroyed"
    {
        state.storage.runs().set_sandbox_id(next.id, sid).await?;
    }
    let final_next = state
        .storage
        .runs()
        .get_by_id(next.id)
        .await?
        .unwrap_or(next);
    if let Err(err) = state.storage.event_bus().notify_run_queued().await {
        tracing::warn!(run_id = %final_next.id, error = %err, "重跑广播 run_queued 失败");
    }
    Ok(Json(serde_json::json!(final_next)))
}

pub async fn stream_or_list_run_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let after_seq = q.after_seq.unwrap_or(0).max(0);
    let wants_json = q.format.as_deref() == Some("json")
        || headers
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s == "application/json");

    if wants_json {
        let rows = state
            .storage
            .runs()
            .list_events_filtered(
                run_id,
                q.node_id.as_deref(),
                q.category.as_deref(),
                after_seq,
                q.limit.unwrap_or(500).clamp(1, 2000),
            )
            .await?;
        return Ok(Json(serde_json::json!({ "items": rows })).into_response());
    }

    let mut listener = state.storage.event_bus().spawn_run_listener(run_id).await?;
    let storage = state.storage.clone();
    let (sse_tx, sse_rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(128);
    tokio::spawn(async move {
        // 回放/增量/游标/终态的共享泵；SSE 只负责把事件行包成传输帧（保留反压）。
        let mut pump =
            crate::routes::run_events_pump::RunEventPump::new(&storage, run_id, after_seq);
        for ev in pump.replay_initial().await {
            let Ok(data) = serde_json::to_string(&ev) else {
                continue;
            };
            let item = SseEvent::default()
                .id(ev.seq.to_string())
                .event(&ev.event_type)
                .data(data);
            if sse_tx.send(Ok(item)).await.is_err() {
                return;
            }
        }
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        let mut listener_closed = false;
        'pump: loop {
            tokio::select! {
                _ = sse_tx.closed() => break,
                msg = listener.recv(), if !listener_closed => {
                    if matches!(msg, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        listener_closed = true;
                    }
                }
                _ = tick.tick() => {}
            }
            for ev in pump.pump_increment().await {
                let Ok(data) = serde_json::to_string(&ev) else {
                    continue;
                };
                let item = SseEvent::default()
                    .id(ev.seq.to_string())
                    .event(&ev.event_type)
                    .data(data);
                if sse_tx.send(Ok(item)).await.is_err() {
                    break 'pump;
                }
            }
            if pump.is_terminal().await {
                break;
            }
        }
    });

    let stream = tokio_stream::wrappers::ReceiverStream::new(sse_rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}
