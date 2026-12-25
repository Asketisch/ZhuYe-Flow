//! 统计分析与工作流运营指标只读接口。

use axum::Json;
use axum::extract::{Query, State};
use flow_domain::RbacAction;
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
    } else if crate::authz::require_platform_admin(&auth).is_err() {
        return Ok(Json(serde_json::json!(
            flow_protocol::AnalyticsSnapshot::default()
        )));
    }
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let snap = state
        .storage
        .analytics()
        .analytics_snapshot(effective_pid, days)
        .await?;
    Ok(Json(serde_json::json!(snap)))
}

pub async fn get_workflow_metrics(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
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
    } else if crate::authz::require_platform_admin(&auth).is_err() {
        return Ok(Json(serde_json::json!({ "items": [] })));
    }
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let items = state
        .storage
        .analytics()
        .workflow_metrics(effective_pid, days)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
