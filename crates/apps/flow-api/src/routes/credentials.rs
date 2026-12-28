#![deny(warnings)]
//! 三级加密凭据管理接口（绝不明文回传）。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, mask_secret_preview};
use flow_protocol::CredentialScope;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ListCredentialsQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct CreateCredentialReq {
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub name: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    pub secret_value: String,
    #[serde(default)]
    pub allowed_node_kinds: Vec<String>,
    #[serde(default)]
    pub allowed_executors: Vec<String>,
    #[serde(default)]
    pub sensitive_output_fields: Vec<String>,
}

fn default_kind() -> String {
    "env_secret".to_string()
}

pub async fn list_credentials(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListCredentialsQuery>,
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
    }
    let items = state
        .storage
        .credentials()
        .list_visible_for_user(auth.user_id, effective_pid)
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn create_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateCredentialReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if req.name.trim().is_empty() || req.secret_value.is_empty() {
        return Err(ApiError::BadRequest(
            "凭据名称和密钥正文不能为空".to_string(),
        ));
    }

    let (scope, owner_uid, proj_id) = match req.scope.as_str() {
        "user_personal" => (CredentialScope::UserPersonal, Some(auth.user_id), None),
        "project_shared" => {
            let pid = req
                .project_id
                .ok_or_else(|| ApiError::BadRequest("项目级凭据必须指定 project_id".to_string()))?;
            require_project_permission(&state, &auth, pid, RbacAction::ManageProjectCredentials)
                .await?;
            (CredentialScope::ProjectShared, None, Some(pid))
        }
        "platform_shared" => {
            crate::authz::require_platform_admin(&auth)?;
            (CredentialScope::PlatformShared, None, None)
        }
        other => {
            return Err(ApiError::BadRequest(format!("不支持的凭据作用域: {other}")));
        }
    };

    let cred_id = Uuid::new_v4();
    let envelope = state
        .vault
        .encrypt(cred_id, scope, req.secret_value.as_bytes())?;
    let preview = mask_secret_preview(&req.secret_value);

    let row = state
        .storage
        .credentials()
        .insert_credential_with_policy(
            cred_id,
            scope.as_str(),
            owner_uid,
            proj_id,
            req.name.trim(),
            req.kind.trim(),
            state.vault.key_version(),
            &envelope,
            &preview,
            &req.allowed_node_kinds,
            &req.allowed_executors,
            &req.sensitive_output_fields,
        )
        .await?;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            proj_id,
            "credential.created",
            "credential",
            &row.id.to_string(),
            serde_json::json!({ "scope": scope.as_str(), "name": row.name }),
        )
        .await;

    Ok(Json(serde_json::json!(row)))
}

pub async fn delete_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let summary = state
        .storage
        .credentials()
        .get_summary(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("凭据不存在".to_string()))?;

    match summary.scope.as_str() {
        "user_personal" => {
            if summary.owner_user_id != Some(auth.user_id)
                && crate::authz::require_platform_admin(&auth).is_err()
            {
                return Err(ApiError::Forbidden("无权删除他人个人凭据".to_string()));
            }
        }
        "project_shared" => {
            let pid = summary
                .project_id
                .ok_or_else(|| ApiError::Internal("凭据缺失 project_id".to_string()))?;
            require_project_permission(&state, &auth, pid, RbacAction::ManageProjectCredentials)
                .await?;
        }
        "platform_shared" => {
            crate::authz::require_platform_admin(&auth)?;
        }
        _ => {
            // 未知作用域一律 fail-closed，避免历史脏数据绕过鉴权。
            return Err(ApiError::Forbidden("未知凭据作用域，拒绝删除".to_string()));
        }
    }

    let deleted = state.storage.credentials().delete(id).await?;
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}
