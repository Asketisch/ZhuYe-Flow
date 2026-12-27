#![deny(warnings)]
//! 分诊隔离队列与结构化澄清卡片回答接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Utc};
use flow_domain::{
    ExistingIssueDigest, RbacAction, WorkflowDigest, build_triage_suggestions,
    validate_branch_name, validate_triage_decision,
};
use flow_protocol::{StructuredQuestionAnswer, StructuredQuestionSpec, TriageStatus};
use flow_storage::{DecideTriageParams, NewTriageIssueParams};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

#[derive(Deserialize)]
pub struct ListTriageQuery {
    pub status: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateTriageReq {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub priority: Option<String>,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub source: Option<String>,
    pub external_ref: Option<String>,
}

#[derive(Deserialize)]
pub struct DecideTriageReq {
    pub action: String,
    /// 仅 `accept` 生效：默认迁入 `backlog`，可指定 `todo`。
    pub target_status: Option<String>,
    pub duplicate_of_issue_id: Option<Uuid>,
    pub snoozed_until: Option<DateTime<Utc>>,
    /// 是否采纳建议中的工作流/优先级（默认不自动改写，仅按显式传入生效）。
    pub apply_workflow_id: Option<Uuid>,
    pub apply_priority: Option<String>,
    /// 接受后是否立即派发关联工作流。
    #[serde(default)]
    pub dispatch_now: bool,
}

#[derive(Deserialize)]
pub struct AnswerQuestionReq {
    #[serde(default)]
    pub answers: std::collections::BTreeMap<String, Value>,
    #[serde(default)]
    pub note: Option<String>,
}

/// 列出项目分诊收件箱条目（自动唤醒到期暂缓条目）。
pub async fn list_triage(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Query(q): Query<ListTriageQuery>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .triage()
        .list_for_project(project_id, q.status.as_deref())
        .await?;
    Ok(Json(json!({ "items": items })))
}

/// 新增一条分诊队列条目（与主看板同表隔离，自动附带离线启发式分诊建议与去重理由）。
pub async fn create_triage(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateTriageReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let title = req.title.trim();
    if title.is_empty() {
        return Err(ApiError::BadRequest("分诊标题不能为空".to_string()));
    }
    if let Some(bb) = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_branch_name(bb).map_err(ApiError::BadRequest)?;
    }

    let existing_rows = state
        .storage
        .issues()
        .list_for_project(project_id, None)
        .await?;
    let existing_digests: Vec<ExistingIssueDigest<'_>> = existing_rows
        .iter()
        .map(|r| ExistingIssueDigest {
            id: r.id,
            seq_num: r.seq_num,
            title: &r.title,
            description: &r.description,
            status: &r.status,
        })
        .collect();

    let wf_rows = state
        .storage
        .workflows()
        .list_for_project(Some(project_id), true)
        .await?;
    let wf_cats: Vec<Option<String>> = wf_rows
        .iter()
        .map(|w| {
            w.resolved_ir
                .get("metadata")
                .and_then(|m| m.get("metric_category"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
        })
        .collect();
    let wf_digests: Vec<WorkflowDigest<'_>> = wf_rows
        .iter()
        .zip(wf_cats.iter())
        .map(|(w, cat)| WorkflowDigest {
            id: w.id,
            key: &w.key,
            name: &w.name,
            category: cat.as_deref(),
        })
        .collect();

    let suggestions =
        build_triage_suggestions(title, &req.description, &existing_digests, &wf_digests);
    let priority = req.priority.as_deref().unwrap_or("medium");
    let source = req.source.as_deref().unwrap_or("manual");
    crate::auth_policy::enforce_user_write_rate_limit("triage_create", auth.user_id)?;

    if let Some(wf_id) = req.workflow_id {
        crate::routes::ownership::ensure_workflow_visible_in_project(&state, project_id, wf_id)
            .await?;
    }
    if let Some(repo_id) = req.repository_id {
        crate::routes::ownership::ensure_repo_in_project(&state, project_id, repo_id).await?;
    }

    let item = state
        .storage
        .triage()
        .create_item(NewTriageIssueParams {
            project_id,
            title,
            description: &req.description,
            priority,
            workflow_id: req.workflow_id,
            repository_id: req.repository_id,
            base_branch: req.base_branch.as_deref(),
            source,
            external_ref: req.external_ref.as_deref(),
            suggestions: &suggestions,
            created_by: Some(auth.user_id),
        })
        .await?;
    crate::routes::project_events::emit_project_event(
        &state,
        project_id,
        "triage.created",
        Some(item.issue_id.to_string()),
        json!({ "seq_num": item.seq_num, "triage_status": item.triage_status }),
    )
    .await;
    Ok(Json(json!(item)))
}

/// 处置单条分诊记录（接受 / 拒绝 / 暂缓唤醒 / 标重 / 重开）。
pub async fn decide_triage(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<DecideTriageReq>,
) -> Result<Json<Value>, ApiError> {
    let cur = state
        .storage
        .triage()
        .get_by_issue_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("分诊记录不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        cur.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;

    let next_status = validate_triage_decision(&req.action).map_err(ApiError::BadRequest)?;
    if next_status == TriageStatus::Snoozed && req.snoozed_until.is_none() {
        return Err(ApiError::BadRequest(
            "暂缓处置必须提供 snoozed_until 唤醒时间".to_string(),
        ));
    }
    if next_status == TriageStatus::Duplicate && req.duplicate_of_issue_id.is_none() {
        return Err(ApiError::BadRequest(
            "标重处置必须提供 duplicate_of_issue_id".to_string(),
        ));
    }
    if let Some(dup_id) = req.duplicate_of_issue_id {
        crate::routes::ownership::ensure_issue_in_project(&state, cur.project_id, dup_id).await?;
    }
    if let Some(wf_id) = req.apply_workflow_id {
        crate::routes::ownership::ensure_workflow_visible_in_project(&state, cur.project_id, wf_id)
            .await?;
    }

    let target_issue_status = match next_status {
        TriageStatus::Accepted => match req.target_status.as_deref() {
            Some("todo") => Some("todo"),
            _ => Some("backlog"),
        },
        TriageStatus::Declined | TriageStatus::Duplicate => Some("cancelled"),
        TriageStatus::Pending | TriageStatus::Snoozed => Some("triage"),
    };

    let updated = state
        .storage
        .triage()
        .decide(DecideTriageParams {
            issue_id,
            next_triage_status: next_status.as_str(),
            target_issue_status,
            duplicate_of_issue_id: req.duplicate_of_issue_id,
            snoozed_until: if next_status == TriageStatus::Snoozed {
                req.snoozed_until
            } else {
                None
            },
            apply_workflow_id: req.apply_workflow_id,
            apply_priority: req.apply_priority.as_deref(),
            decided_by: auth.user_id,
        })
        .await?;

    let mut dispatched_run_id = None;
    if next_status == TriageStatus::Accepted
        && req.dispatch_now
        && let Some(wf_id) = req.apply_workflow_id.or(updated.workflow_id)
    {
        let trigger_req = TriggerRunReq {
            inputs: json!({
                "task_title": updated.title,
                "task_description": updated.description,
                "issue_seq": updated.seq_num,
            }),
            skip_preflight: false,
            repository_id: updated.repository_id,
            base_branch: updated.base_branch.clone(),
            work_branch: None,
            issue_id: Some(updated.issue_id),
            sandbox_overrides: None,
        };
        let run = start_workflow_run_internal(&state, &auth, wf_id, trigger_req).await?;
        if let Err(err) = state
            .storage
            .issues()
            .bind_dispatched_run(updated.issue_id, run.id)
            .await
        {
            tracing::warn!(issue_id = %updated.issue_id, run_id = %run.id, error = %err, "绑定分诊派发 Run 失败");
        }
        dispatched_run_id = Some(run.id);
    }

    crate::routes::project_events::emit_project_event(
        &state,
        cur.project_id,
        "triage.decided",
        Some(updated.issue_id.to_string()),
        json!({ "triage_status": updated.triage_status, "dispatched_run_id": dispatched_run_id }),
    )
    .await;

    Ok(Json(json!({
        "item": updated,
        "dispatched_run_id": dispatched_run_id,
    })))
}

/// 删除分诊条目（未接受连带删除底层 `triage` Issue；已接受仅删除分诊元数据）。
pub async fn delete_triage(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let cur = state
        .storage
        .triage()
        .get_by_issue_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("分诊记录不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        cur.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let deleted = state
        .storage
        .triage()
        .delete_item(cur.project_id, issue_id)
        .await?;
    crate::routes::project_events::emit_project_event(
        &state,
        cur.project_id,
        "triage.deleted",
        Some(issue_id.to_string()),
        json!({ "deleted": deleted }),
    )
    .await;
    Ok(Json(json!({ "deleted": deleted })))
}

/// 提交对某条结构化澄清提问卡片的答复，并尝试同步唤醒关联 Run。
pub async fn answer_issue_question(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((issue_id, comment_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<AnswerQuestionReq>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let comment = state
        .storage
        .issues()
        .get_comment_by_id(comment_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("评论不存在".to_string()))?;
    if comment.issue_id != issue_id {
        return Err(ApiError::BadRequest("评论不属于指定工作项".to_string()));
    }
    let Some(raw_q) = comment.question_json else {
        return Err(ApiError::BadRequest(
            "该评论不包含结构化澄清卡片".to_string(),
        ));
    };
    let spec: StructuredQuestionSpec = serde_json::from_value(raw_q)
        .map_err(|e| ApiError::Internal(format!("卡片解析失败: {e}")))?;
    for q in &spec.questions {
        if q.required {
            let val = req.answers.get(&q.id);
            let empty = match val {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) => s.trim().is_empty(),
                Some(Value::Array(arr)) => arr.is_empty(),
                _ => false,
            };
            if empty {
                return Err(ApiError::BadRequest(format!("请先作答必填项：{}", q.label)));
            }
        }
    }
    let ans = StructuredQuestionAnswer {
        answers: req.answers,
        note: req.note,
    };
    let ans_json = serde_json::to_value(&ans).unwrap_or_else(|_| json!({}));
    let updated = state
        .storage
        .issues()
        .answer_question_comment(comment_id, &ans_json, auth.user_id)
        .await?;

    // 若澄清卡片关联了非终态 Run，则注入答复载荷、落盘事件并唤醒调度队列。
    if let Some(linked_run_id) = comment.linked_run_id {
        match state
            .storage
            .runs()
            .record_question_answer_on_run(issue.project_id, linked_run_id, comment_id, &ans_json)
            .await
        {
            Ok(is_suspended) => {
                use flow_storage::EventBus;
                let _ = state
                    .storage
                    .event_bus()
                    .publish(&flow_protocol::FlowEvent::new(
                        linked_run_id,
                        None,
                        flow_protocol::FlowEventCategory::Control,
                        "question.answered",
                        json!({
                            "issue_id": issue_id,
                            "comment_id": comment_id,
                            "answered_by": auth.user_id,
                            "answers": ans_json,
                        }),
                    ))
                    .await;
                if is_suspended {
                    let _ = state.storage.event_bus().notify_run_queued().await;
                }
            }
            Err(err) => {
                tracing::warn!(
                    issue_id = %issue_id,
                    run_id = %linked_run_id,
                    error = %err,
                    "将澄清卡片答复注入关联 Run 失败"
                );
            }
        }
    }
    crate::routes::project_events::emit_project_event(
        &state,
        issue.project_id,
        "question.answered",
        Some(issue_id.to_string()),
        json!({ "comment_id": comment_id, "linked_run_id": comment.linked_run_id }),
    )
    .await;
    Ok(Json(json!(updated)))
}
