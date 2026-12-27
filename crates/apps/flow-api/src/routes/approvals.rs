#![deny(warnings)]
//! 人工审批收件箱与乐观锁裁决接口（Approve / Guide / Reject）。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, validate_and_normalize_inputs, validate_jump_target};
use flow_protocol::{FlowEvent, FlowEventCategory, InputFieldSpec, WorkflowSnapshot};
use flow_storage::EventBus;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListApprovalsQuery {
    #[serde(default = "default_true")]
    pub only_pending: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
pub struct DecideApprovalReq {
    pub decision: String,
    pub feedback: Option<String>,
    pub reject_to: Option<String>,
    #[serde(default)]
    pub input_values: Option<BTreeMap<String, serde_json::Value>>,
    pub lock_version: i32,
}

pub async fn list_approvals(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListApprovalsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let is_admin = crate::authz::require_platform_admin(&auth).is_ok();
    let mut items = state
        .storage
        .approvals()
        .list_for_user(auth.user_id, is_admin, q.only_pending)
        .await?;
    if let Some(bound_pid) = auth.token_project_id {
        items.retain(|a| a.project_id == Some(bound_pid));
    }
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_approval(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let row = state
        .storage
        .approvals()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("审批记录不存在".to_string()))?;
    if let Some(pid) = row.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    Ok(Json(serde_json::json!(row)))
}

pub async fn decide_approval(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<DecideApprovalReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = state
        .storage
        .approvals()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("审批记录不存在".to_string()))?;

    if let Some(pid) = existing.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::DecideApproval).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    crate::routes::approvals_evidence::ensure_approval_actor_allowed(&state, &auth, &existing)
        .await?;

    let next_status = match req.decision.as_str() {
        "approve" => "approved",
        "guide" => "guided",
        "reject" => "rejected",
        "submit" => "submitted",
        "continue" => "continued",
        "jump" => "jumped",
        "ignore" => "ignored",
        other => {
            return Err(ApiError::BadRequest(format!(
                "不支持的交互决策 `{other}`（支持 approve / guide / reject / submit / continue / jump / ignore）"
            )));
        }
    };

    if matches!(req.decision.as_str(), "reject" | "jump")
        && let Some(target) = req
            .reject_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && let Some(run) = state.storage.runs().get_by_id(existing.run_id).await?
    {
        let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot)
            .map_err(|e| ApiError::Internal(format!("解析运行快照失败，拒绝跳过跳转校验: {e}")))?;
        validate_jump_target(&snap.workflow, &existing.node_id, target, false)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    }

    let schema: Vec<InputFieldSpec> =
        serde_json::from_value(existing.input_schema.clone()).unwrap_or_default();
    let input_json = if let Some(vals) = req.input_values.as_ref() {
        if matches!(req.decision.as_str(), "approve" | "submit" | "continue") {
            let validated =
                validate_and_normalize_inputs(&schema, vals).map_err(ApiError::BadRequest)?;
            Some(serde_json::json!(validated.values))
        } else {
            Some(serde_json::json!(vals))
        }
    } else if matches!(req.decision.as_str(), "approve" | "submit" | "continue")
        && !schema.is_empty()
    {
        let validated = validate_and_normalize_inputs(&schema, &BTreeMap::new())
            .map_err(ApiError::BadRequest)?;
        Some(serde_json::json!(validated.values))
    } else {
        None
    };

    let updated = state
        .storage
        .approvals()
        .resolve_interaction_with_lock(
            id,
            req.lock_version,
            next_status,
            &req.decision,
            req.feedback.as_deref(),
            req.reject_to.as_deref(),
            input_json.as_ref(),
            auth.user_id,
        )
        .await?;

    state
        .storage
        .runs()
        .requeue_run(updated.run_id, None)
        .await?;

    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            updated.run_id,
            Some(updated.node_id.clone()),
            FlowEventCategory::Control,
            "approval.decided",
            serde_json::json!({
                "approval_id": updated.id,
                "decision": req.decision,
                "decided_by": auth.user_id,
                "reject_to": updated.reject_to,
            }),
        ))
        .await;
    let _ = state.storage.event_bus().notify_run_queued().await;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            updated.project_id,
            "approval.decided",
            "approval",
            &updated.id.to_string(),
            serde_json::json!({ "decision": req.decision, "run_id": updated.run_id }),
        )
        .await;
    if let Some(pid) = updated.project_id {
        crate::routes::project_events::emit_project_event(
            &state,
            pid,
            "approval.decided",
            Some(updated.id.to_string()),
            serde_json::json!({ "run_id": updated.run_id, "decision": req.decision }),
        )
        .await;
    }

    Ok(Json(serde_json::json!(updated)))
}
