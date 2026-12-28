#![deny(warnings)]
//! 定时任务守卫控制面路由：配置前置检测脚本、`ends_at` 截止时间、完成收口与熔断人工恢复。

use axum::Json;
use axum::extract::{Path, State};
use chrono::{DateTime, Utc};
use flow_domain::RbacAction;
use flow_domain::schedule_guard::{validate_check_script_name, validate_ends_at_update};
use flow_storage::ScheduleGuardUpdate;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Debug, Deserialize)]
pub struct UpdateScheduleGuardReq {
    /// 可选：设置/清空前置检测脚本纯文件名（`""` 或 `null` 表示清空）。
    pub check_script: Option<Option<String>>,
    /// 可选：设置/清空临时截止时间（`null` 表示取消截止时间）。
    pub ends_at: Option<Option<DateTime<Utc>>>,
    /// 可选：人工恢复已暂停或已结束任务。
    #[serde(default)]
    pub resume: bool,
    /// 可选：清零连续失败计数与退避时间。
    #[serde(default)]
    pub reset_backoff: bool,
}

/// 更新指定定时任务的守卫配置（仅允许项目编辑者/管理员人工操作）。
pub async fn update_schedule_guard(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, schedule_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<UpdateScheduleGuardReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let sched = state
        .storage
        .schedules_ext()
        .get_extended_schedule(schedule_id)
        .await?
        .filter(|s| s.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("定时任务不存在".to_string()))?;

    let validated_script = match req.check_script {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) if raw.trim().is_empty() => Some(None),
        Some(Some(raw)) => Some(Some(
            validate_check_script_name(&raw).map_err(ApiError::BadRequest)?,
        )),
    };

    let next_ends_at_effective = req.ends_at.unwrap_or(sched.ends_at);
    // PAT 令牌视为自动化主体，禁止擅自延后截止时间或恢复已结束的临时任务。
    let is_human_actor = auth.token_scopes.is_none() && auth.token_project_id.is_none();
    validate_ends_at_update(
        is_human_actor,
        sched.ended_at.is_some(),
        sched.ends_at,
        next_ends_at_effective,
        req.resume,
    )
    .map_err(ApiError::Forbidden)?;

    let patch = ScheduleGuardUpdate {
        check_script: validated_script,
        ends_at: req.ends_at,
        enabled: req.resume.then_some(true),
        clear_ended: req.resume,
        clear_failure_streak: req.resume || req.reset_backoff,
    };
    let updated = state
        .storage
        .schedules_ext()
        .update_guard_config(schedule_id, &patch)
        .await?;
    Ok(Json(json!(updated)))
}

/// 幂等标记临时定时任务已完成并暂停后续触发（`end_reason = 'done'`）。
pub async fn complete_schedule(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, schedule_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let sched = state
        .storage
        .schedules_ext()
        .get_extended_schedule(schedule_id)
        .await?
        .filter(|s| s.project_id == project_id)
        .ok_or_else(|| ApiError::NotFound("定时任务不存在".to_string()))?;
    let updated = state
        .storage
        .schedules_ext()
        .mark_schedule_ended(sched.id, "done")
        .await?;
    let cancelled = state
        .storage
        .schedules_ext()
        .cancel_queued_runs_for_workflow(sched.workflow_id, sched.project_id)
        .await
        .unwrap_or(0);
    Ok(Json(json!({
        "already_ended": updated.is_none(),
        "schedule": updated.unwrap_or(sched),
        "cancelled_queued_runs": cancelled,
    })))
}

/// 挂载定时任务守卫路由到 `/api/v1`。
pub fn mount_routes(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router
        .route(
            "/projects/{project_id}/schedules/{schedule_id}/guard",
            axum::routing::put(update_schedule_guard),
        )
        .route(
            "/projects/{project_id}/schedules/{schedule_id}/complete",
            axum::routing::post(complete_schedule),
        )
}
