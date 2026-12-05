//! 统计分析与工作流运营指标只读接口。

use axum::Json;
use axum::extract::{Query, State};
use flow_domain::{PlatformRole, RbacAction};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct AnalyticsQuery {
    pub project_id: Option<Uuid>,
    pub days: Option<i32>,
}

pub async fn get_analytics(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Ok(Json(serde_json::json!(
            flow_protocol::AnalyticsSnapshot::default()
        )));
    }
    let snap = state
        .storage
        .analytics()
        .analytics_snapshot(q.project_id, q.days.unwrap_or(30))
        .await?;
    Ok(Json(serde_json::json!(snap)))
}

pub async fn get_workflow_metrics(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Ok(Json(serde_json::json!({ "items": [] })));
    }
    let items = state
        .storage
        .analytics()
        .workflow_metrics(q.project_id, q.days.unwrap_or(30))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
