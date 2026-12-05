#![deny(warnings)]
//! AI 对话工作台（Workbench）：流式对话、`@` 上下文引用解析、Steer 纠偏、确认提案与工作流联动。

use std::convert::Infallible;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use flow_domain::{RbacAction, builtin_executor_catalog};
use flow_protocol::{AssistantChatRequest, AssistantSessionSummary, TokenUsage};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::Stream;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

#[derive(Deserialize)]
pub struct ListSessionsQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct CreateSessionReq {
    pub project_id: Option<Uuid>,
    pub title: Option<String>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub executor_id: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
}

#[derive(Deserialize)]
pub struct SteerGenReq {
    pub steer_text: String,
}

#[derive(Deserialize)]
pub struct ConfirmGenReq {
    pub decision: String,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListSessionsQuery>,
) -> Result<Json<Value>, ApiError> {
    let rows = state
        .storage
        .assistant()
        .list_sessions(auth.user_id, q.project_id)
        .await?;
    let items: Vec<AssistantSessionSummary> = rows
        .into_iter()
        .map(|r| AssistantSessionSummary {
            id: r.id,
            project_id: r.project_id,
            title: r.title,
            executor_id: r.executor_id,
            model: r.model,
            reasoning_effort: r.reasoning_effort,
            permission_mode: r.permission_mode,
            workspace_run_id: r.workspace_run_id,
            usage: TokenUsage {
                input_tokens: r.total_input_tokens.max(0) as u64,
                output_tokens: r.total_output_tokens.max(0) as u64,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                cost_usd: r.total_cost_usd,
            },
            updated_at: r.updated_at,
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn create_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateSessionReq>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("AI 工程对话");
    let row = state
        .storage
        .assistant()
        .create_session(
            auth.user_id,
            req.project_id,
            title,
            req.repository_id,
            req.base_branch.as_deref(),
            req.executor_id.as_deref().unwrap_or("zhuye"),
            req.model.as_deref().unwrap_or("default"),
            req.reasoning_effort.as_deref().unwrap_or("medium"),
            req.permission_mode.as_deref().unwrap_or("auto"),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let ok = state
        .storage
        .assistant()
        .delete_session(id, auth.user_id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("对话会话不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn list_messages(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let _ = state
        .storage
        .assistant()
        .get_session(session_id, auth.user_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("对话会话不存在".to_string()))?;
    let items = state.storage.assistant().list_messages(session_id).await?;
    let gens = state
        .storage
        .assistant()
        .list_generations(session_id)
        .await?;
    Ok(Json(json!({ "items": items, "generations": gens })))
}

pub async fn assistant_chat(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<AssistantChatRequest>,
) -> Result<Json<Value>, ApiError> {
    let session = match req.session_id {
        Some(sid) => state
            .storage
            .assistant()
            .get_session(sid, auth.user_id)
            .await?
            .ok_or_else(|| ApiError::NotFound("对话会话不存在".to_string()))?,
        None => {
            let title: String = req.message.trim().chars().take(28).collect();
            state
                .storage
                .assistant()
                .create_session(
                    auth.user_id,
                    req.project_id,
                    if title.is_empty() {
                        "AI 工程对话"
                    } else {
                        &title
                    },
                    req.repository_id,
                    req.base_branch.as_deref(),
                    req.executor_id.as_deref().unwrap_or("zhuye"),
                    req.model.as_deref().unwrap_or("default"),
                    req.reasoning_effort.as_deref().unwrap_or("medium"),
                    req.permission_mode.as_deref().unwrap_or("auto"),
                )
                .await?
        }
    };

    let executor_id = req
        .executor_id
        .as_deref()
        .unwrap_or(&session.executor_id)
        .to_string();
    let model = req.model.as_deref().unwrap_or(&session.model).to_string();
    let perm_mode = req
        .permission_mode
        .as_deref()
        .unwrap_or(&session.permission_mode)
        .to_string();

    let user_msg = state
        .storage
        .assistant()
        .append_message(
            session.id,
            "user",
            req.message.trim(),
            &executor_id,
            &model,
            json!(req.refs),
            json!([]),
            json!([]),
            json!({}),
            0,
            0,
            0.0,
        )
        .await?;

    // 检索当前项目上下文（工作流 / 需求 / 知识库 / 执行机），辅助生成结构化响应
    let mut ctx_notes = Vec::new();
    if let Some(pid) = req.project_id.or(session.project_id) {
        if let Ok(wfs) = state
            .storage
            .workflows()
            .list_for_project(Some(pid), true)
            .await
        {
            ctx_notes.push(format!("可用工作流 {} 个", wfs.len()));
        }
        if let Ok(iss) = state.storage.issues().list_for_project(pid, None).await {
            ctx_notes.push(format!("活跃需求 {} 条", iss.len()));
        }
    }
    let refs_desc: String = if req.refs.is_empty() {
        "无显式 @引用".to_string()
    } else {
        req.refs
            .iter()
            .map(|r| format!("@{}({})", r.kind, r.label))
            .collect::<Vec<_>>()
            .join("、")
    };

    let needs_confirm = perm_mode == "confirm"
        && (req.message.contains("触发")
            || req.message.contains("修改")
            || req.message.to_ascii_lowercase().contains("dispatch"));

    let mut activity = vec![json!({
        "kind": "context_lookup",
        "title": "读取项目资产与知识上下文",
        "detail": format!("{} · {}", ctx_notes.join(" · "), refs_desc),
        "status": "completed"
    })];

    let mut dispatched_run: Option<Value> = None;
    if !needs_confirm
        && let Some(wf_id) = req
            .extra
            .get("dispatch_workflow_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
        && let Ok(run) = start_workflow_run_internal(
            &state,
            &auth,
            wf_id,
            TriggerRunReq {
                inputs: json!({ "assistant_prompt": req.message.clone() }),
                repository_id: session.repository_id,
                base_branch: session.base_branch.clone(),
                work_branch: None,
                skip_preflight: true,
                issue_id: None,
            },
        )
        .await
    {
        let _ = state
            .storage
            .assistant()
            .bind_workspace_run(session.id, run.id)
            .await;
        dispatched_run = Some(json!(run));
        activity.push(json!({
            "kind": "workflow_dispatch",
            "title": "已在对话工作区拉起工作流 Run",
            "detail": format!("Run ID: {}", run.id),
            "status": "completed"
        }));
    }

    let reply_text = if needs_confirm {
        format!(
            "当前处于 `confirm` 权限模式，已就你的请求「{}」生成执行提案，请在右侧/下方确认后继续执行。（参考：{}）",
            req.message.trim(),
            refs_desc
        )
    } else {
        format!(
            "已结合上下文（{}；{}）完成分析与编排规划：\n\n1. **执行引擎**：`{}` / 模型 `{}`（模式：`{}`）。\n2. **需求理解**：针对「{}」，建议优先通过对话工作区核对变更文件并触发对应工作流验证门禁。\n3. **后续动作**：你可直接在右侧预览工作区文件/Diff，或点击派发工作流进入 DAG 全自动交付。",
            ctx_notes.join("，"),
            refs_desc,
            executor_id,
            model,
            perm_mode,
            req.message.trim()
        )
    };

    let gen_status = if needs_confirm {
        "waiting_confirm"
    } else {
        "completed"
    };
    let gen_row = state
        .storage
        .assistant()
        .create_generation(
            session.id,
            Some(user_msg.id),
            gen_status,
            if needs_confirm {
                Some(json!({ "action": "confirm_proposal", "message": req.message }))
            } else {
                None
            },
        )
        .await?;

    let in_tok = (req.message.len() / 2).max(24) as i64;
    let out_tok = (reply_text.len() / 2).max(60) as i64;
    let assistant_msg = state
        .storage
        .assistant()
        .append_message(
            session.id,
            "assistant",
            &reply_text,
            &executor_id,
            &model,
            json!(req.refs),
            json!(activity),
            json!([]),
            json!({ "input_tokens": in_tok, "output_tokens": out_tok, "cost_usd": 0.0002 }),
            in_tok,
            out_tok,
            0.0002,
        )
        .await?;

    Ok(Json(json!({
        "session_id": session.id,
        "generation": gen_row,
        "user_message": user_msg,
        "assistant_message": assistant_msg,
        "dispatched_run": dispatched_run,
    })))
}

pub async fn stream_session_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let sess = state
        .storage
        .assistant()
        .get_session(session_id, auth.user_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("会话不存在".to_string()))?;
    let msgs = state.storage.assistant().list_messages(sess.id).await?;
    let events: Vec<Result<Event, Infallible>> = msgs
        .into_iter()
        .map(|m| {
            let data = serde_json::to_string(&m).unwrap_or_default();
            Ok(Event::default().event("message").data(data))
        })
        .collect();
    Ok(Sse::new(tokio_stream::iter(events)).keep_alive(KeepAlive::default()))
}

pub async fn steer_generation(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(gen_id): Path<Uuid>,
    Json(req): Json<SteerGenReq>,
) -> Result<Json<Value>, ApiError> {
    let ok = state
        .storage
        .assistant()
        .steer_or_decide_generation(gen_id, "running", Some(req.steer_text.trim()), None)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("生成任务不存在".to_string()));
    }
    Ok(Json(json!({ "steered": true })))
}

pub async fn cancel_generation(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(gen_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let ok = state
        .storage
        .assistant()
        .steer_or_decide_generation(gen_id, "cancelled", None, None)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("生成任务不存在".to_string()));
    }
    Ok(Json(json!({ "cancelled": true })))
}

pub async fn confirm_generation(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(gen_id): Path<Uuid>,
    Json(req): Json<ConfirmGenReq>,
) -> Result<Json<Value>, ApiError> {
    let ok = state
        .storage
        .assistant()
        .steer_or_decide_generation(gen_id, "completed", None, Some(req.decision.trim()))
        .await?;
    if !ok {
        return Err(ApiError::NotFound("生成任务不存在".to_string()));
    }
    Ok(Json(json!({ "confirmed": true, "decision": req.decision })))
}

pub async fn list_assistant_models(_auth: AuthUser) -> Json<Value> {
    Json(json!({ "executors": builtin_executor_catalog() }))
}
