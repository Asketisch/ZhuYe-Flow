//! 团队需求工作项（Issues）与评论、流程派发管理接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, validate_branch_name};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

#[derive(Deserialize)]
pub struct ListIssuesQuery {
    pub status: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateIssueReq {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub priority: Option<String>,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub assignee_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct UpdateIssueReq {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub delivery_url: Option<String>,
    pub assignee_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct AddCommentReq {
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub question: Option<flow_protocol::StructuredQuestionSpec>,
}

#[derive(Deserialize)]
pub struct DispatchIssueReq {
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub work_branch: Option<String>,
    #[serde(default)]
    pub inputs: serde_json::Value,
    #[serde(default)]
    pub skip_preflight: bool,
}

pub async fn list_issues(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Query(q): Query<ListIssuesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .issues()
        .list_for_project(project_id, q.status.as_deref())
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateIssueReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    if req.title.trim().is_empty() {
        return Err(ApiError::BadRequest("需求标题不能为空".to_string()));
    }
    let priority = req.priority.as_deref().unwrap_or("medium");
    if let Some(bb) = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_branch_name(bb).map_err(ApiError::BadRequest)?;
    }
    if let Some(wf_id) = req.workflow_id {
        crate::routes::ownership::ensure_workflow_visible_in_project(&state, project_id, wf_id)
            .await?;
    }
    if let Some(repo_id) = req.repository_id {
        crate::routes::ownership::ensure_repo_in_project(&state, project_id, repo_id).await?;
    }
    if let Some(assignee_id) = req.assignee_id {
        crate::routes::ownership::ensure_member_in_project(&state, project_id, assignee_id).await?;
    }
    let row = state
        .storage
        .issues()
        .create(
            project_id,
            req.title.trim(),
            &req.description,
            priority,
            req.workflow_id,
            req.repository_id,
            req.base_branch.as_deref(),
            req.assignee_id,
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(serde_json::json!(row)))
}

pub async fn get_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = state
        .storage
        .issues()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(&state, &auth, row.project_id, RbacAction::ReadProject).await?;
    let comments = state.storage.issues().list_comments(id).await?;
    Ok(Json(
        serde_json::json!({ "issue": row, "comments": comments }),
    ))
}

pub async fn update_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateIssueReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cur = state
        .storage
        .issues()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        cur.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    if let Some(bb) = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_branch_name(bb).map_err(ApiError::BadRequest)?;
    }
    if let Some(url) = req
        .delivery_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(ApiError::BadRequest(
            "delivery_url 必须以 http:// 或 https:// 开头".to_string(),
        ));
    }
    if let Some(wf_id) = req.workflow_id {
        crate::routes::ownership::ensure_workflow_visible_in_project(&state, cur.project_id, wf_id)
            .await?;
    }
    if let Some(repo_id) = req.repository_id {
        crate::routes::ownership::ensure_repo_in_project(&state, cur.project_id, repo_id).await?;
    }
    if let Some(assignee_id) = req.assignee_id {
        crate::routes::ownership::ensure_member_in_project(&state, cur.project_id, assignee_id)
            .await?;
    }
    let updated = state
        .storage
        .issues()
        .update(
            id,
            req.title.as_deref(),
            req.description.as_deref(),
            req.status.as_deref(),
            req.priority.as_deref(),
            req.workflow_id,
            req.repository_id,
            req.base_branch.as_deref(),
            req.delivery_url.as_deref(),
            req.assignee_id,
        )
        .await?;
    Ok(Json(serde_json::json!(updated)))
}

pub async fn delete_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cur = state
        .storage
        .issues()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        cur.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    state.storage.issues().delete(id).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn add_comment(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AddCommentReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cur = state
        .storage
        .issues()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        cur.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let (body, question_json) = if let Some(spec) = req.question.as_ref() {
        flow_domain::validate_question_spec(spec).map_err(ApiError::BadRequest)?;
        let fallback_md = if req.body.trim().is_empty() {
            flow_domain::render_question_markdown(spec)
        } else {
            req.body.trim().to_string()
        };
        let q_val = serde_json::to_value(spec)
            .map_err(|e| ApiError::Internal(format!("序列化澄清卡片失败: {e}")))?;
        (fallback_md, Some(q_val))
    } else {
        if req.body.trim().is_empty() {
            return Err(ApiError::BadRequest("评论内容不能为空".to_string()));
        }
        (req.body.trim().to_string(), None)
    };
    let row = state
        .storage
        .issues()
        .add_comment_with_question(id, Some(auth.user_id), &body, question_json.as_ref())
        .await?;
    // 同步提取普通评论中的 #seq / wf:key / run:id / sbx:id / @role 建立反向引用。
    let parsed_refs: Vec<(String, String, String)> = flow_domain::extract_entity_references(&body)
        .into_iter()
        .map(|r| (r.dst_type, r.dst_id, r.excerpt))
        .collect();
    if !parsed_refs.is_empty()
        && let Err(err) = state
            .storage
            .activity_refs()
            .replace_references(
                cur.project_id,
                "issue",
                &id.to_string(),
                &row.id.to_string(),
                &parsed_refs,
            )
            .await
    {
        tracing::warn!(issue_id = %id, comment_id = %row.id, error = %err, "更新普通评论反向引用失败");
    }
    if let Err(err) = state
        .storage
        .activity_refs()
        .record_activity(
            cur.project_id,
            "issue",
            &id.to_string(),
            "user",
            Some(&auth.user_id.to_string()),
            "commented",
            &serde_json::json!({ "refs_count": parsed_refs.len() }),
            &body,
        )
        .await
    {
        tracing::warn!(issue_id = %id, comment_id = %row.id, error = %err, "记录评论活动失败");
    }
    crate::routes::project_events::emit_project_event(
        &state,
        cur.project_id,
        "comment.created",
        Some(id.to_string()),
        serde_json::json!({ "comment_id": row.id, "refs_indexed": parsed_refs.len() }),
    )
    .await;
    Ok(Json(serde_json::json!(row)))
}

pub async fn dispatch_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<DispatchIssueReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;

    let workflow_id = req.workflow_id.or(issue.workflow_id).ok_or_else(|| {
        ApiError::BadRequest("工作项未绑定工作流，请在派发时指定 workflow_id".to_string())
    })?;

    let mut inputs_obj = req.inputs.as_object().cloned().unwrap_or_default();
    inputs_obj
        .entry("task_title".to_string())
        .or_insert_with(|| serde_json::json!(issue.title));
    inputs_obj
        .entry("task_description".to_string())
        .or_insert_with(|| serde_json::json!(issue.description));
    inputs_obj
        .entry("issue_seq".to_string())
        .or_insert_with(|| serde_json::json!(issue.seq_num));

    let trigger_req = TriggerRunReq {
        inputs: serde_json::Value::Object(inputs_obj),
        skip_preflight: req.skip_preflight,
        repository_id: req.repository_id.or(issue.repository_id),
        base_branch: req.base_branch.or(issue.base_branch.clone()),
        work_branch: req.work_branch,
        issue_id: Some(issue.id),
        sandbox_overrides: None,
    };
    let run = start_workflow_run_internal(&state, &auth, workflow_id, trigger_req).await?;
    let updated_issue = state
        .storage
        .issues()
        .bind_dispatched_run(issue.id, run.id)
        .await?;
    Ok(Json(
        serde_json::json!({ "issue": updated_issue, "run": run }),
    ))
}
