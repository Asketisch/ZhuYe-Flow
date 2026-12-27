#![deny(warnings)]
//! P1-5 统一实体活动流、单层线程化评论降噪过滤与自动双向反向引用路由。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, extract_entity_references};
use flow_storage::NewThreadedCommentParams;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ThreadedCommentsQuery {
    /// `discussion`（仅人工讨论）、`summary`（含 Agent 摘要）、`all`（全部动态）。
    pub mode: Option<String>,
    /// 可选过滤可见性：`internal` / `external`。
    pub visibility: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateThreadedCommentReq {
    pub body: String,
    pub parent_comment_id: Option<Uuid>,
    pub entry_kind: Option<String>,
    pub visibility: Option<String>,
    pub linked_run_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct ActivitiesQuery {
    pub entity_type: String,
    pub entity_id: String,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct BacklinksQuery {
    pub dst_type: String,
    pub dst_id: String,
}

pub async fn list_threaded_comments(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Query(q): Query<ThreadedCommentsQuery>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(&state, &auth, issue.project_id, RbacAction::ReadProject).await?;
    let mode = q.mode.as_deref().unwrap_or("summary");
    let vis = q
        .visibility
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(v) = vis
        && !matches!(v, "internal" | "external")
    {
        return Err(ApiError::BadRequest("visibility 不合法".to_string()));
    }
    let items = state
        .storage
        .activity_refs()
        .list_comments_filtered(issue_id, mode, vis)
        .await?;
    Ok(Json(json!({ "items": items, "mode": mode })))
}

pub async fn add_threaded_comment(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<CreateThreadedCommentReq>,
) -> Result<Json<Value>, ApiError> {
    let body = req.body.trim();
    if body.is_empty() {
        return Err(ApiError::BadRequest("评论内容不能为空".to_string()));
    }
    let entry_kind = req.entry_kind.as_deref().unwrap_or("human_comment");
    if !matches!(
        entry_kind,
        "human_comment" | "agent_summary" | "agent_trace" | "system_event"
    ) {
        return Err(ApiError::BadRequest("entry_kind 不合法".to_string()));
    }
    let visibility = req.visibility.as_deref().unwrap_or("internal");
    if !matches!(visibility, "internal" | "external") {
        return Err(ApiError::BadRequest("visibility 不合法".to_string()));
    }
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;

    if let Some(pid) = req.parent_comment_id {
        crate::routes::ownership::ensure_comment_in_issue(&state, issue_id, pid).await?;
    }
    if let Some(rid) = req.linked_run_id {
        crate::routes::ownership::ensure_run_in_project(&state, issue.project_id, rid).await?;
    }

    let cid = state
        .storage
        .activity_refs()
        .add_threaded_comment(NewThreadedCommentParams {
            issue_id,
            author_user_id: Some(auth.user_id),
            body,
            parent_comment_id: req.parent_comment_id,
            entry_kind,
            visibility,
            linked_run_id: req.linked_run_id,
        })
        .await?;

    // 自动提取评论中的 #seq / wf:key / run:id / sbx:id / @role 建立双向反向引用。
    let parsed_refs: Vec<(String, String, String)> = extract_entity_references(body)
        .into_iter()
        .map(|r| (r.dst_type, r.dst_id, r.excerpt))
        .collect();
    if !parsed_refs.is_empty()
        && let Err(err) = state
            .storage
            .activity_refs()
            .replace_references(
                issue.project_id,
                "issue",
                &issue_id.to_string(),
                &cid.to_string(),
                &parsed_refs,
            )
            .await
    {
        tracing::warn!(issue_id = %issue_id, comment_id = %cid, error = %err, "更新评论反向引用失败");
    }

    if let Err(err) = state
        .storage
        .activity_refs()
        .record_activity(
            issue.project_id,
            "issue",
            &issue_id.to_string(),
            "user",
            Some(&auth.user_id.to_string()),
            "commented",
            &json!({ "entry_kind": entry_kind, "refs_count": parsed_refs.len() }),
            body,
        )
        .await
    {
        tracing::warn!(issue_id = %issue_id, comment_id = %cid, error = %err, "记录评论活动失败");
    }

    crate::routes::project_events::emit_project_event(
        &state,
        issue.project_id,
        "comment.created",
        Some(issue_id.to_string()),
        json!({ "comment_id": cid, "refs_indexed": parsed_refs.len() }),
    )
    .await;

    Ok(Json(json!({
        "id": cid,
        "issue_id": issue_id,
        "entry_kind": entry_kind,
        "refs_indexed": parsed_refs.len(),
    })))
}

pub async fn list_activities(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Query(q): Query<ActivitiesQuery>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .activity_refs()
        .list_activities(
            project_id,
            &q.entity_type,
            &q.entity_id,
            q.limit.unwrap_or(50),
        )
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn list_backlinks(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Query(q): Query<BacklinksQuery>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .activity_refs()
        .list_backlinks(project_id, &q.dst_type, &q.dst_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}
