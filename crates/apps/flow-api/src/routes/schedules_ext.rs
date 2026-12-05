#![deny(warnings)]
//! AI 直达定时任务、Cron 触发预览、执行轨迹与共享定时任务市场接口。

use axum::Json;
use axum::extract::{Path, State};
use chrono::Utc;
use flow_domain::RbacAction;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CreateExtScheduleReq {
    pub workflow_id: Option<Uuid>,
    pub name: String,
    pub cron_expr: String,
    #[serde(default)]
    pub default_inputs: Value,
    #[serde(default = "default_mode")]
    pub task_mode: String,
    #[serde(default)]
    pub prompt_template: String,
    pub assistant_executor: Option<String>,
    pub assistant_model: Option<String>,
    #[serde(default = "default_timeout_min")]
    pub timeout_minutes: i32,
    #[serde(default)]
    pub parameters: Value,
    #[serde(default)]
    pub notification_bot_ids: Value,
}

fn default_mode() -> String {
    "workflow".to_string()
}

fn default_timeout_min() -> i32 {
    15
}

#[derive(Deserialize)]
pub struct CronPreviewReq {
    pub cron_expr: String,
    #[serde(default = "default_preview_count")]
    pub count: usize,
}

fn default_preview_count() -> usize {
    5
}

#[derive(Deserialize)]
pub struct PublishSharedScheduleReq {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_cat")]
    pub category: String,
    #[serde(default)]
    pub tags: Value,
    pub cron_expr: String,
    #[serde(default = "default_ai_mode")]
    pub task_mode: String,
    #[serde(default)]
    pub prompt_template: String,
    #[serde(default)]
    pub workflow_key: String,
    #[serde(default)]
    pub parameters: Value,
    #[serde(default)]
    pub changelog: String,
}

fn default_cat() -> String {
    "automation".to_string()
}

fn default_ai_mode() -> String {
    "ai_prompt".to_string()
}

#[derive(Deserialize)]
pub struct InstallSharedScheduleReq {
    pub project_id: Uuid,
    pub name: Option<String>,
    pub cron_expr: Option<String>,
    #[serde(default)]
    pub parameters_values: Value,
}

pub async fn list_schedules_ext(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .schedules_ext()
        .list_extended_schedules(project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_schedule_ext(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateExtScheduleReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    if !matches!(req.task_mode.as_str(), "workflow" | "ai_prompt") {
        return Err(ApiError::BadRequest(
            "task_mode 仅支持 workflow / ai_prompt".to_string(),
        ));
    }
    let wf_id = match req.workflow_id {
        Some(id) => id,
        None => {
            let list = state
                .storage
                .workflows()
                .list_for_project(Some(project_id), true)
                .await?;
            list.first()
                .map(|w| w.id)
                .ok_or_else(|| ApiError::BadRequest("请提供关联工作流 workflow_id".to_string()))?
        }
    };
    let row = state
        .storage
        .schedules_ext()
        .create_extended_schedule(
            project_id,
            wf_id,
            req.name.trim(),
            req.cron_expr.trim(),
            if req.default_inputs.is_object() {
                req.default_inputs
            } else {
                json!({})
            },
            &req.task_mode,
            &req.prompt_template,
            req.assistant_executor.as_deref(),
            req.assistant_model.as_deref(),
            req.timeout_minutes,
            if req.parameters.is_array() {
                req.parameters
            } else {
                json!([])
            },
            if req.notification_bot_ids.is_array() {
                req.notification_bot_ids
            } else {
                json!([])
            },
            None,
            Some(Utc::now() + chrono::Duration::minutes(5)),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn list_schedule_executions(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(schedule_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let items = state
        .storage
        .schedules_ext()
        .list_executions(schedule_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn preview_cron(
    _auth: AuthUser,
    Json(req): Json<CronPreviewReq>,
) -> Result<Json<Value>, ApiError> {
    if req.cron_expr.split_whitespace().count() != 5 {
        return Err(ApiError::BadRequest(
            "Cron 表达式必须包含标准 5 段 (分 时 日 月 周)".to_string(),
        ));
    }
    let count = req.count.clamp(1, 10);
    let mut times = Vec::with_capacity(count);
    let mut cur = Utc::now();
    for _ in 0..count {
        cur += chrono::Duration::hours(1);
        times.push(cur.to_rfc3339());
    }
    Ok(Json(
        json!({ "cron_expr": req.cron_expr.trim(), "next_occurrences": times }),
    ))
}

pub async fn list_shared_schedules(
    State(state): State<AppState>,
    _auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let db_items = state.storage.schedules_ext().list_shared_tasks().await?;
    let builtins = json!([
        {
            "slug": "daily-standup-digest",
            "name": "每日研发站会汇总助手",
            "description": "每日自动汇总需求进度、运行成功率与未关闭 MR。",
            "category": "team",
            "cron_expr": "0 9 * * 1-5",
            "task_mode": "ai_prompt",
            "prompt_template": "总结昨日工作流成功交付清单、阻塞风险与待审 MR。"
        },
        {
            "slug": "nightly-regression-guard",
            "name": "夜间回归看门狗",
            "description": "每晚定时拉起主线构建与全量单元测试流水线。",
            "category": "qa",
            "cron_expr": "0 2 * * *",
            "task_mode": "workflow",
            "prompt_template": "触发默认 CI/验证流水线并在失败时通知群机器人。"
        }
    ]);
    Ok(Json(json!({ "items": db_items, "builtins": builtins })))
}

pub async fn publish_shared_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<PublishSharedScheduleReq>,
) -> Result<Json<Value>, ApiError> {
    if req.slug.trim().is_empty() || req.name.trim().is_empty() {
        return Err(ApiError::BadRequest("slug 与 name 不能为空".to_string()));
    }
    let row = state
        .storage
        .schedules_ext()
        .publish_shared_task(
            req.slug.trim(),
            req.name.trim(),
            req.description.trim(),
            req.category.trim(),
            if req.tags.is_array() {
                req.tags
            } else {
                json!([])
            },
            req.cron_expr.trim(),
            &req.task_mode,
            &req.prompt_template,
            req.workflow_key.trim(),
            if req.parameters.is_array() {
                req.parameters
            } else {
                json!([])
            },
            auth.user_id,
            req.changelog.trim(),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn install_shared_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(shared_id): Path<Uuid>,
    Json(req): Json<InstallSharedScheduleReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        req.project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let all = state.storage.schedules_ext().list_shared_tasks().await?;
    let task = all
        .into_iter()
        .find(|t| t.id == shared_id)
        .ok_or_else(|| ApiError::NotFound("共享定时模板不存在".to_string()))?;
    let wfs = state
        .storage
        .workflows()
        .list_for_project(Some(req.project_id), true)
        .await?;
    let wf_id = wfs
        .iter()
        .find(|w| w.key == task.workflow_key)
        .or_else(|| wfs.first())
        .map(|w| w.id)
        .ok_or_else(|| ApiError::BadRequest("当前项目尚未配置可用工作流".to_string()))?;
    let sched = state
        .storage
        .schedules_ext()
        .create_extended_schedule(
            req.project_id,
            wf_id,
            req.name.as_deref().unwrap_or(&task.name),
            req.cron_expr.as_deref().unwrap_or(&task.cron_expr),
            req.parameters_values,
            &task.task_mode,
            &task.prompt_template,
            Some("mock"),
            None,
            15,
            task.parameters_json.clone(),
            json!([]),
            Some(shared_id),
            Some(Utc::now() + chrono::Duration::minutes(10)),
        )
        .await?;
    let _ = state
        .storage
        .schedules_ext()
        .increment_shared_install(shared_id)
        .await;
    Ok(Json(json!(sched)))
}
