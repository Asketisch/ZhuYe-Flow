#![deny(warnings)]
//! Run 节点交互控制接口：结构化等待输入响应、前置节点拓扑跳转、影响面预览与动态断点配置。

use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{
    RbacAction, compute_jump_impact, compute_predecessors, validate_and_normalize_inputs,
    validate_jump_target,
};
use flow_protocol::{
    FlowEvent, FlowEventCategory, InputFieldSpec, JumpTargetCandidate, NodeKind, PauseMode,
    PendingJumpSpec, RuntimeBreakpoints, WorkflowSnapshot, WorkspaceJumpPolicy,
};
use flow_storage::{ApplyJumpParams, EventBus};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

#[derive(Deserialize)]
pub struct SubmitNodeInputReq {
    #[serde(default = "default_submit_action")]
    pub action: String,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub jump_to: Option<String>,
    #[serde(default)]
    pub lock_version: Option<i32>,
}

fn default_submit_action() -> String {
    "submit".to_string()
}

#[derive(Deserialize)]
pub struct JumpToNodeReq {
    #[serde(default)]
    pub from_node_id: Option<String>,
    pub target_node_id: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub inputs: BTreeMap<String, Value>,
    #[serde(default)]
    pub variables_patch: BTreeMap<String, Value>,
    #[serde(default)]
    pub workspace_policy: WorkspaceJumpPolicy,
    #[serde(default)]
    pub pause_mode: PauseMode,
}

fn node_kind_label(kind: &NodeKind) -> String {
    match kind {
        NodeKind::Task { executor } => format!("task:{executor}"),
        NodeKind::Agent { .. } => "agent".to_string(),
        NodeKind::Approval { .. } => "approval".to_string(),
        NodeKind::SubFlow { .. } => "sub_flow".to_string(),
        NodeKind::Discussion { .. } => "discussion".to_string(),
        NodeKind::Join => "join".to_string(),
    }
}

/// 查询当前节点的全部合法可跳转前置节点（含拓扑距离、受影响需重置节点与将标 stale 产物数）。
pub async fn list_jump_targets(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, node_id)): Path<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    if !snap.workflow.nodes.iter().any(|n| n.id == node_id) {
        return Err(ApiError::NotFound(format!("节点 `{node_id}` 不存在")));
    }

    let preds = compute_predecessors(&snap.workflow, &node_id);
    let node_runs = state.storage.runs().list_node_runs(run_id).await?;
    let artifacts = state
        .storage
        .artifacts()
        .list_for_run(run_id, false)
        .await?;

    let mut latest_status: HashMap<String, String> = HashMap::new();
    let mut latest_sha: HashMap<String, String> = HashMap::new();
    for nr in &node_runs {
        if nr.is_finally {
            continue;
        }
        latest_status.insert(nr.node_id.clone(), nr.status.clone());
        if let Some(sha) = &nr.git_head_sha {
            latest_sha.insert(nr.node_id.clone(), sha.clone());
        }
    }

    let mut candidates: Vec<JumpTargetCandidate> = Vec::new();
    for n in &snap.workflow.nodes {
        let distance = if n.id == node_id {
            Some(0usize)
        } else {
            preds.get(&n.id).copied()
        };
        let Some(dist) = distance else {
            continue;
        };
        let impact = compute_jump_impact(&snap.workflow, &n.id);
        let stale_count = artifacts
            .iter()
            .filter(|a| impact.contains(&a.node_id))
            .count();
        candidates.push(JumpTargetCandidate {
            node_id: n.id.clone(),
            title: n.title.clone(),
            kind: node_kind_label(&n.kind),
            status: latest_status
                .get(&n.id)
                .cloned()
                .unwrap_or_else(|| "pending".to_string()),
            distance: dist,
            is_self: n.id == node_id,
            reset_nodes: impact.into_iter().collect(),
            stale_artifact_count: stale_count,
            git_head_sha: latest_sha.get(&n.id).cloned(),
        });
    }

    candidates.sort_by_key(|c| (c.distance, c.node_id.clone()));
    Ok(Json(json!({ "items": candidates })))
}

/// 提交等待中节点的人工交互结果（放行 / 提交结构化输入 / 引导重跑本节点 / 跳转前置节点）。
pub async fn submit_node_input(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, node_id)): Path<(Uuid, String)>,
    Json(req): Json<SubmitNodeInputReq>,
) -> Result<Json<Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    if let Some(pid) = run.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::DecideApproval).await?;
    }

    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;
    if !snap.workflow.nodes.iter().any(|n| n.id == node_id) {
        return Err(ApiError::NotFound(format!("节点 `{node_id}` 不存在")));
    }

    let pending = state
        .storage
        .approvals()
        .list_by_run(run_id)
        .await?
        .into_iter()
        .rfind(|a| a.node_id == node_id && a.status == "pending")
        .ok_or_else(|| {
            ApiError::Conflict(format!("节点 `{node_id}` 当前没有等待处理的交互请求"))
        })?;

    crate::routes::approvals_evidence::ensure_approval_actor_allowed(&state, &auth, &pending)
        .await?;

    let (next_status, decision) = match req.action.as_str() {
        "approve" => ("approved", "approve"),
        "submit" => ("submitted", "submit"),
        "continue" => ("continued", "continue"),
        "guide" => ("guided", "guide"),
        "reject" => ("rejected", "reject"),
        "jump" => ("jumped", "jump"),
        "ignore" => ("ignored", "ignore"),
        other => {
            return Err(ApiError::BadRequest(format!(
                "不支持的交互操作 `{other}`（支持 approve / submit / continue / guide / reject / jump / ignore）"
            )));
        }
    };

    if matches!(decision, "reject" | "jump")
        && let Some(target) = req
            .jump_to
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        validate_jump_target(&snap.workflow, &node_id, target, false)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    }

    let schema: Vec<InputFieldSpec> =
        serde_json::from_value(pending.input_schema.clone()).unwrap_or_default();
    let input_json = if matches!(decision, "approve" | "submit" | "continue")
        && (!schema.is_empty() || !req.values.is_empty())
    {
        let validated =
            validate_and_normalize_inputs(&schema, &req.values).map_err(ApiError::BadRequest)?;
        Some(json!(validated.values))
    } else if !req.values.is_empty() {
        Some(json!(req.values))
    } else {
        None
    };

    let lock_ver = req.lock_version.ok_or_else(|| {
        ApiError::BadRequest("缺少乐观锁版本号 lock_version，请刷新后重试".to_string())
    })?;
    let updated = state
        .storage
        .approvals()
        .resolve_interaction_with_lock(
            pending.id,
            lock_ver,
            next_status,
            decision,
            req.feedback.as_deref(),
            req.jump_to.as_deref(),
            input_json.as_ref(),
            auth.user_id,
        )
        .await?;

    state.storage.runs().requeue_run(run_id, None).await?;
    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            Some(node_id.clone()),
            FlowEventCategory::Control,
            "node.input_submitted",
            json!({
                "interaction_id": updated.id,
                "action": decision,
                "jump_to": updated.reject_to,
                "by": auth.user_id,
            }),
        ))
        .await;
    let _ = state.storage.event_bus().notify_run_queued().await;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            run.project_id,
            "run.node_input_submitted",
            "run",
            &run_id.to_string(),
            json!({ "node_id": node_id, "action": decision, "jump_to": updated.reject_to }),
        )
        .await;

    Ok(Json(json!({ "ok": true, "interaction": updated })))
}

/// 统一跳转到前置节点接口（支持停态/挂起态立即重置子图，也支持运行态登记异步安全接管跳转）。
pub async fn jump_to_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<JumpToNodeReq>,
) -> Result<Json<Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    if run.status == "waiting_approval" {
        if let Some(pid) = run.project_id {
            crate::auth::require_project_permission(&state, &auth, pid, RbacAction::DecideApproval)
                .await?;
        } else {
            crate::authz::require_platform_admin(&auth)?;
        }
    }
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    if !snap
        .workflow
        .nodes
        .iter()
        .any(|n| n.id == req.target_node_id)
    {
        return Err(ApiError::NotFound(format!(
            "跳转目标节点 `{}` 不存在",
            req.target_node_id
        )));
    }
    if let Some(from_id) = req.from_node_id.as_deref().filter(|s| !s.trim().is_empty()) {
        validate_jump_target(&snap.workflow, from_id, &req.target_node_id, false)
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    }
    crate::authz::reject_reserved_variable_keys(Some(&req.variables_patch))?;

    let reason = req
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("人工触发跳转到前置节点")
        .to_string();

    if matches!(run.status.as_str(), "running" | "queued") {
        let pj = PendingJumpSpec {
            from_node_id: req.from_node_id.clone(),
            target_node_id: req.target_node_id.clone(),
            reason: reason.clone(),
            feedback: req.feedback.clone(),
            inputs: req.inputs,
            variables_patch: req.variables_patch,
            workspace_policy: req.workspace_policy,
            requested_by: Some(auth.user_id),
        };
        let updated = state
            .storage
            .runs()
            .set_pending_jump(run_id, &pj, req.pause_mode)
            .await?;
        let _ = state.storage.event_bus().notify_run_queued().await;
        return Ok(Json(json!({
            "ok": true,
            "deferred": true,
            "run": updated,
        })));
    }

    let reset_ids: Vec<String> = compute_jump_impact(&snap.workflow, &req.target_node_id)
        .into_iter()
        .collect();
    let updated = state
        .storage
        .runs()
        .apply_jump_on_idle_run(ApplyJumpParams {
            run_id,
            from_node_id: req.from_node_id.as_deref(),
            target_node_id: &req.target_node_id,
            reset_ids: &reset_ids,
            reason: &reason,
            feedback: req.feedback.as_deref(),
            inputs: &req.inputs,
            variables_patch: &req.variables_patch,
            workspace_policy: req.workspace_policy,
            actor_user_id: Some(auth.user_id),
        })
        .await?;

    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            req.from_node_id.clone(),
            FlowEventCategory::Control,
            "node.jumped_back",
            json!({
                "source_node": req.from_node_id,
                "target_node": req.target_node_id,
                "reset_nodes": reset_ids,
                "reason": reason,
                "trigger": "human",
            }),
        ))
        .await;
    let _ = state.storage.event_bus().notify_run_queued().await;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            run.project_id,
            "run.jumped_back",
            "run",
            &run_id.to_string(),
            json!({
                "from_node_id": req.from_node_id,
                "target_node_id": req.target_node_id,
                "reset_count": reset_ids.len(),
            }),
        )
        .await;

    Ok(Json(json!({
        "ok": true,
        "deferred": false,
        "reset_nodes": reset_ids,
        "run": updated,
    })))
}

/// 动态配置当前 Run 任意节点的运行期断点（执行前 / 执行后暂停）。
pub async fn set_run_breakpoints(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Json(req): Json<RuntimeBreakpoints>,
) -> Result<Json<Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    for nid in req.before.iter().chain(req.after.iter()) {
        if !snap.workflow.nodes.iter().any(|n| n.id == *nid) {
            return Err(ApiError::BadRequest(format!("断点目标节点 `{nid}` 不存在")));
        }
    }

    let updated = state
        .storage
        .runs()
        .update_runtime_breakpoints(run_id, &req)
        .await?;
    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            None,
            FlowEventCategory::Control,
            "run.breakpoints_updated",
            json!(req),
        ))
        .await;

    Ok(Json(json!({
        "ok": true,
        "runtime_breakpoints": updated.runtime_breakpoints,
        "run": updated,
    })))
}
