#![deny(warnings)]
//! P1-3 / P1-4 控制面接口：Pin Data、单节点试跑、增量图补丁与工作区双向租约交接。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{RbacAction, apply_graph_patch_ops, to_toml_pretty, validate_workflow_ir};
use flow_protocol::{GraphPatchOp, RunKind, WorkflowIr};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_platform_admin;
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

#[derive(Deserialize)]
pub struct UpsertPinReq {
    pub payload_json: Value,
    pub source_run_id: Option<Uuid>,
    #[serde(default)]
    pub is_trimmed: bool,
}

#[derive(Deserialize)]
pub struct TestNodeRunReq {
    #[serde(default)]
    pub inputs: Value,
    #[serde(default)]
    pub pinned_outputs: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
pub struct PatchGraphReq {
    pub ir: WorkflowIr,
    pub ops: Vec<GraphPatchOp>,
}

#[derive(Deserialize)]
pub struct CreateHandoffReq {
    pub source_kind: String,
    pub source_id: Uuid,
    pub target_kind: String,
    pub target_id: Option<Uuid>,
    pub sandbox_id: Option<Uuid>,
    #[serde(default)]
    pub metadata_json: Value,
    pub ttl_secs: Option<i64>,
}

#[derive(Deserialize)]
pub struct FinishHandoffReq {
    pub lease_token: String,
    pub status: String,
}

pub async fn list_pins(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let items = state
        .storage
        .debug_pins()
        .list_pins(workflow_id, auth.user_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn upsert_pin(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((workflow_id, node_id)): Path<(Uuid, String)>,
    Json(req): Json<UpsertPinReq>,
) -> Result<Json<Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::TriggerAndOperateRun).await?;
        if let Some(srid) = req.source_run_id {
            crate::routes::ownership::ensure_run_in_project(&state, pid, srid).await?;
        }
    } else {
        require_platform_admin(&auth)?;
    }
    let row = state
        .storage
        .debug_pins()
        .upsert_pin(
            workflow_id,
            auth.user_id,
            &node_id,
            &req.payload_json,
            req.source_run_id,
            req.is_trimmed,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_pin(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((workflow_id, node_id)): Path<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::TriggerAndOperateRun).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    let deleted = state
        .storage
        .debug_pins()
        .delete_pin(workflow_id, auth.user_id, &node_id)
        .await?;
    Ok(Json(json!({ "deleted": deleted })))
}

/// 发起隔离的单节点调试试跑（`run_kind = 'single_node_debug'`，不污染生产快照）。
pub async fn test_run_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((workflow_id, node_id)): Path<(Uuid, String)>,
    Json(req): Json<TestNodeRunReq>,
) -> Result<Json<Value>, ApiError> {
    crate::auth_policy::enforce_user_write_rate_limit("node_test_run", auth.user_id)?;
    let wf = state
        .storage
        .workflows()
        .get_by_id(workflow_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("工作流不存在".to_string()))?;
    if let Some(pid) = wf.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::TriggerAndOperateRun).await?;
    } else {
        require_platform_admin(&auth)?;
    }
    if let Ok(ir) = serde_json::from_value::<WorkflowIr>(wf.resolved_ir.clone()) {
        let valid_ids: std::collections::BTreeSet<&str> =
            ir.nodes.iter().map(|n| n.id.as_str()).collect();
        if !valid_ids.contains(node_id.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "目标调试节点 `{node_id}` 不存在于工作流定义中"
            )));
        }
        for pinned_id in req.pinned_outputs.keys() {
            if !valid_ids.contains(pinned_id.as_str()) {
                return Err(ApiError::BadRequest(format!(
                    "Pin 输出节点 `{pinned_id}` 不存在于工作流定义中，已拒绝未读取输入"
                )));
            }
        }
    }
    let mut inputs = if req.inputs.is_object() {
        req.inputs
    } else {
        json!({})
    };
    if let Some(obj) = inputs.as_object_mut() {
        obj.insert("__debug_target_node__".to_string(), json!(node_id));
        obj.insert("__debug_pinned__".to_string(), json!(req.pinned_outputs));
    }
    let run = start_workflow_run_internal(
        &state,
        &auth,
        workflow_id,
        TriggerRunReq {
            inputs,
            skip_preflight: false,
            repository_id: None,
            base_branch: None,
            work_branch: None,
            issue_id: None,
            sandbox_overrides: None,
        },
    )
    .await?;
    state
        .storage
        .debug_pins()
        .mark_run_lineage(
            run.id,
            RunKind::SingleNodeDebug.as_str(),
            None,
            Some(&node_id),
            None,
        )
        .await?;
    Ok(Json(
        json!({ "run": run, "run_kind": "single_node_debug", "target_node_id": node_id }),
    ))
}

/// 应用 Studio AI 增量图编排补丁并返回校验结果与规范 TOML。
pub async fn patch_graph(
    State(_state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<PatchGraphReq>,
) -> Result<Json<Value>, ApiError> {
    crate::auth_policy::enforce_user_write_rate_limit("patch_graph", auth.user_id)?;
    let (next_ir, applied_count) =
        apply_graph_patch_ops(&req.ir, &req.ops).map_err(ApiError::BadRequest)?;
    validate_workflow_ir(&next_ir).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let canonical_toml =
        to_toml_pretty(&next_ir).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(Json(json!({
        "applied_count": applied_count,
        "resolved_ir": next_ir,
        "canonical_toml": canonical_toml,
    })))
}

pub async fn list_handoff_jobs(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .handoff_jobs()
        .list_for_project(project_id, 50)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_handoff_job(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateHandoffReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    if !matches!(req.source_kind.as_str(), "conversation" | "run")
        || !matches!(req.target_kind.as_str(), "conversation" | "run")
    {
        return Err(ApiError::BadRequest(
            "交接端类型仅支持 conversation/run".to_string(),
        ));
    }
    if req.source_kind == "run" {
        crate::routes::ownership::ensure_run_in_project(&state, project_id, req.source_id).await?;
    }
    if req.target_kind == "run"
        && let Some(tid) = req.target_id
    {
        crate::routes::ownership::ensure_run_in_project(&state, project_id, tid).await?;
    }
    if let Some(sbx_id) = req.sandbox_id {
        crate::routes::ownership::ensure_sandbox_in_project(&state, project_id, sbx_id).await?;
    }
    let job = state
        .storage
        .handoff_jobs()
        .create_handoff(
            Some(project_id),
            &req.source_kind,
            req.source_id,
            &req.target_kind,
            req.target_id,
            req.sandbox_id,
            &req.metadata_json,
            req.ttl_secs.unwrap_or(1800),
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(json!(job)))
}

pub async fn finish_handoff_job(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, job_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<FinishHandoffReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    if !matches!(req.status.as_str(), "completed" | "released" | "failed") {
        return Err(ApiError::BadRequest("交接终态不合法".to_string()));
    }
    let job = state
        .storage
        .handoff_jobs()
        .finish_handoff(project_id, job_id, &req.lease_token, &req.status)
        .await?;
    Ok(Json(json!(job)))
}
