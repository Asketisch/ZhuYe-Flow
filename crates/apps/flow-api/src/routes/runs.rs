#![deny(warnings)]
//! Run 触发、暂停/恢复/取消/重跑、SSE 实时事件流与产物下载接口。

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use flow_domain::{PlatformRole, RbacAction, validate_branch_name};
use flow_protocol::{
    FlowEvent, FlowEventCategory, RuleSpec, SandboxStatus, SkillSpec, WorkflowIr, WorkflowSnapshot,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::assets_extra::compute_extended_preflight;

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

pub(crate) async fn build_frozen_snapshot(
    state: &AppState,
    wf: &flow_storage::WorkflowRow,
) -> Result<WorkflowSnapshot, ApiError> {
    let ir: WorkflowIr = serde_json::from_value(wf.resolved_ir.clone())
        .map_err(|e| ApiError::Internal(format!("解析工作流快照失败: {e}")))?;
    let catalog = state.storage.catalog();
    let all_roles = catalog.list_roles(wf.project_id).await?;
    let all_skills = catalog.list_skills(wf.project_id).await?;
    let all_mcps = catalog.list_mcps(wf.project_id).await?;
    let all_rules = catalog.list_rules(wf.project_id).await?;

    let mut roles = BTreeMap::new();
    for r in all_roles {
        if let Ok(spec) = serde_json::from_value(r.spec_json) {
            roles.insert(r.key, spec);
        }
    }
    let mut skills = BTreeMap::new();
    for s in all_skills {
        let files: BTreeMap<String, String> =
            serde_json::from_value(s.files_json).unwrap_or_default();
        skills.insert(
            s.key.clone(),
            SkillSpec {
                key: s.key,
                name: s.name,
                content: s.content,
                files,
            },
        );
    }
    let mut mcp_servers = BTreeMap::new();
    for m in all_mcps {
        if let Ok(spec) = serde_json::from_value(m.spec_json) {
            mcp_servers.insert(m.key, spec);
        }
    }
    let mut rules = BTreeMap::new();
    for rl in all_rules {
        rules.insert(
            rl.key.clone(),
            RuleSpec {
                key: rl.key,
                name: rl.name,
                description: rl.description,
                content: rl.content,
                priority: rl.priority,
                shared: rl.shared,
            },
        );
    }

    Ok(WorkflowSnapshot {
        workflow: ir,
        roles,
        skills,
        mcp_servers,
        rules,
        frozen_at: Utc::now(),
    })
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
    }

    if let Some(bb) = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_branch_name(bb).map_err(ApiError::BadRequest)?;
    }
    if let Some(wb) = req
        .work_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_branch_name(wb).map_err(ApiError::BadRequest)?;
    }

    let snapshot = build_frozen_snapshot(state, &wf).await?;
    if !req.skip_preflight {
        let report =
            compute_extended_preflight(state, auth.user_id, wf.project_id, &snapshot.workflow)
                .await?;
        if !report.ready {
            return Err(ApiError::BadRequest(format!(
                "启动前预检未通过: {}",
                serde_json::to_string(&report.issues).unwrap_or_default()
            )));
        }
    }

    let inputs = if req.inputs.is_object() {
        req.inputs
    } else {
        serde_json::json!({})
    };
    let rev = wf.published_revision.unwrap_or(wf.current_revision);
    let snap_json = serde_json::to_value(&snapshot)
        .map_err(|e| ApiError::Internal(format!("序列化快照失败: {e}")))?;

    let run = state
        .storage
        .runs()
        .create_run(
            wf.project_id,
            wf.id,
            rev,
            None,
            Some(auth.user_id),
            snap_json,
            inputs,
            serde_json::json!({}),
        )
        .await?;

    if req.repository_id.is_some() || req.base_branch.is_some() || req.work_branch.is_some() {
        state
            .storage
            .runs()
            .set_git_context(
                run.id,
                req.repository_id,
                req.base_branch.as_deref(),
                req.work_branch.as_deref(),
                None,
            )
            .await?;
    }
    if let Some(iid) = req.issue_id {
        state.storage.runs().set_issue_id(run.id, iid).await?;
    }

    let final_run = state.storage.runs().get_by_id(run.id).await?.unwrap_or(run);

    let _ = state.storage.event_bus().notify_run_queued().await;
    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            wf.project_id,
            "run.triggered",
            "run",
            &final_run.id.to_string(),
            serde_json::json!({ "workflow_key": wf.key, "revision": rev }),
        )
        .await;

    Ok(final_run)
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
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
        let items = state
            .storage
            .runs()
            .list_for_project(Some(pid), q.limit.unwrap_or(50))
            .await?;
        return Ok(Json(serde_json::json!({ "items": items })));
    }
    let is_admin = auth.platform_role == PlatformRole::PlatformAdmin;
    let projects = state
        .storage
        .projects()
        .list_for_user(auth.user_id, is_admin)
        .await?;
    let mut items = Vec::new();
    for p in projects {
        let mut sub = state
            .storage
            .runs()
            .list_for_project(Some(p.id), q.limit.unwrap_or(20))
            .await?;
        items.append(&mut sub);
    }
    items.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    items.truncate(q.limit.unwrap_or(50) as usize);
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
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("仅管理员可操作全局 Run".to_string()));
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

pub async fn pause_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    state.storage.runs().request_pause(run_id, true).await?;
    Ok(Json(serde_json::json!({ "ok": true, "action": "pause" })))
}

pub async fn resume_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    state.storage.runs().request_pause(run_id, false).await?;
    let _ = state.storage.event_bus().notify_run_queued().await;
    Ok(Json(serde_json::json!({ "ok": true, "action": "resume" })))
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
            .publish(&FlowEvent {
                seq: 0,
                run_id,
                node_id: None,
                category: FlowEventCategory::Lifecycle,
                event_type: "run.cancelled".to_string(),
                payload: serde_json::json!({ "by": auth.user_id }),
                timestamp: Utc::now(),
            })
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
    let _ = state.storage.event_bus().notify_run_queued().await;
    Ok(Json(serde_json::json!(next)))
}

pub async fn stream_or_list_run_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let after_seq = q.after_seq.unwrap_or(0);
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
                q.limit.unwrap_or(500),
            )
            .await?;
        return Ok(Json(serde_json::json!({ "items": rows })).into_response());
    }

    let mut listener = state.storage.event_bus().spawn_run_listener(run_id).await?;
    let storage = state.storage.clone();
    let (sse_tx, sse_rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(128);
    tokio::spawn(async move {
        let mut cursor = after_seq;
        if let Ok(initial) = storage.runs().list_events_after(run_id, cursor, 500).await {
            for ev in initial {
                cursor = cursor.max(ev.seq);
                if let Ok(data) = serde_json::to_string(&ev) {
                    let item = SseEvent::default()
                        .id(ev.seq.to_string())
                        .event(&ev.event_type)
                        .data(data);
                    if sse_tx.send(Ok(item)).await.is_err() {
                        return;
                    }
                }
            }
        }
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            if let Ok(Some(run)) = storage.runs().get_by_id(run_id).await
                && matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
            {
                break;
            }
            tokio::select! {
                _ = sse_tx.closed() => break,
                msg = listener.recv() => {
                    if msg.is_err() {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
                _ = tick.tick() => {}
            }
            if let Ok(batch) = storage.runs().list_events_after(run_id, cursor, 200).await {
                for ev in batch {
                    cursor = cursor.max(ev.seq);
                    if let Ok(data) = serde_json::to_string(&ev) {
                        let item = SseEvent::default()
                            .id(ev.seq.to_string())
                            .event(&ev.event_type)
                            .data(data);
                        if sse_tx.send(Ok(item)).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    });

    let stream = tokio_stream::wrappers::ReceiverStream::new(sse_rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}
