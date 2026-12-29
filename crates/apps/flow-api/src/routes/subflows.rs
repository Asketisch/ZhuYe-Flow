#![deny(warnings)]
//! 子工作流调用关联查询 API（`GET /api/v1/runs/{id}/subflows`）。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::RbacAction;
use flow_storage::SubflowInvocationRow;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

/// 列出指定父 Run 触发的全部子工作流调用记录（含挂起/唤醒状态与产出映射）。
pub async fn list_run_subflows(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Vec<SubflowInvocationRow>>, ApiError> {
    let _run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let rows = state
        .storage
        .subflow_invocations()
        .list_by_parent_run(run_id)
        .await?;
    Ok(Json(rows))
}
