#![deny(warnings)]
//! 可移植工作流包（`.ifpkg`）导出与导入控制面接口（含 SHA-256 校验与拓扑验证）。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::RbacAction;
use flow_domain::package::{WorkflowPackage, export_workflow_package, verify_and_unpack_package};
use flow_protocol::WorkflowIr;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::authz::require_platform_admin;
use crate::error::ApiError;

/// 导出指定工作流为带 SHA-256 摘要的 `.ifpkg` 包。
pub async fn export_package(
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
    let ir: WorkflowIr = serde_json::from_value(wf.resolved_ir.clone())
        .map_err(|e| ApiError::Internal(format!("工作流 IR 解析失败: {e}")))?;
    let pkg = export_workflow_package(&ir).map_err(ApiError::BadRequest)?;
    Ok(Json(json!(pkg)))
}

/// 校验并导入 `.ifpkg` 工作流包到指定项目（强制验证 SHA-256 摘要与图拓扑）。
pub async fn import_package(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(pkg): Json<WorkflowPackage>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(
        &state,
        &auth,
        project_id,
        RbacAction::EditWorkflowAndCatalog,
    )
    .await?;
    let ir = verify_and_unpack_package(&pkg).map_err(ApiError::BadRequest)?;
    let wf = state
        .storage
        .workflows()
        .upsert_workflow(
            Some(project_id),
            false,
            ir.extends.as_deref(),
            &pkg.canonical_toml,
            &ir,
            Some(auth.user_id),
            false,
        )
        .await?;
    Ok(Json(json!({
        "workflow": wf,
        "sha256": pkg.manifest.sha256,
        "schema_version": pkg.manifest.schema_version,
    })))
}
