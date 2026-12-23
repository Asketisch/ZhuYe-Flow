//! 工作流命名运行端点（Deploy as API）。
//!
//! 对标"每个已发布工作流获得稳定 HTTP 运行入口"的发布语义：
//! 外部系统（CI、IM 机器人、其他服务）无需知晓内部工作流 ID，
//! 以 `POST /api/v1/run/{endpoint_name}` 携带调用者凭据即可触发，
//! 执行身份与权限与平台内触发完全一致（调用者经 RBAC 校验）。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::RbacAction;
use serde_json::json;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::{TriggerRunReq, start_workflow_run_internal};

/// 命名端点运行请求体：与平台内触发一致（inputs + 触发参数）。
#[derive(serde::Deserialize)]
pub struct RunEndpointReq {
    #[serde(default)]
    pub inputs: serde_json::Value,
    #[serde(default)]
    pub skip_preflight: bool,
    pub repository_id: Option<uuid::Uuid>,
    pub base_branch: Option<String>,
    pub work_branch: Option<String>,
    pub issue_id: Option<uuid::Uuid>,
}

impl From<RunEndpointReq> for TriggerRunReq {
    fn from(req: RunEndpointReq) -> Self {
        Self {
            inputs: req.inputs,
            skip_preflight: req.skip_preflight,
            repository_id: req.repository_id,
            base_branch: req.base_branch,
            work_branch: req.work_branch,
            issue_id: req.issue_id,
            sandbox_overrides: None,
        }
    }
}

/// `POST /run/{endpoint_name}`：按命名端点触发已发布工作流。
pub async fn run_by_endpoint(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(endpoint_name): Path<String>,
    Json(req): Json<RunEndpointReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let wf = state
        .storage
        .workflows()
        .get_published_by_endpoint_name(endpoint_name.trim())
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("运行端点 `{endpoint_name}` 不存在或未发布")))?;

    // 端点归属项目的触发权限：命名端点不绕过 RBAC，仅是寻址方式不同。
    if let Some(pid) = wf.project_id {
        crate::auth::require_project_permission(
            &state,
            &auth,
            pid,
            RbacAction::TriggerAndOperateRun,
        )
        .await?;
    } else if auth.platform_role != flow_domain::PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "全局蓝图端点仅平台管理员可触发".to_string(),
        ));
    }

    let run = start_workflow_run_internal(&state, &auth, wf.id, req.into()).await?;
    // 返回附带工作流寻址信息，便于调用方建立"端点 → 运行"关联。
    let mut body = json!(run);
    body["endpoint_name"] = json!(endpoint_name);
    body["workflow_id"] = json!(wf.id);
    Ok(Json(body))
}
