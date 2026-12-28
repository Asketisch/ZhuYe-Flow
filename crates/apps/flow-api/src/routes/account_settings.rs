#![deny(warnings)]
//! 个人偏好设置、个人 Git SSH/HTTP 凭据、GitHub 连接、平台账号管理、受信任主机与执行器模型目录。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, builtin_executor_catalog, mask_secret_preview};
use flow_protocol::CredentialScope;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, hash_password, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct SaveGitCredReq {
    pub kind: String,
    pub label: String,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_git_user")]
    pub username: String,
    #[serde(default)]
    pub public_key: String,
    pub secret: String,
}

fn default_host() -> String {
    "*".to_string()
}

fn default_git_user() -> String {
    "git".to_string()
}

#[derive(Deserialize)]
pub struct SaveGithubReq {
    pub token: String,
    #[serde(default)]
    pub username: String,
}

#[derive(Deserialize)]
pub struct ResetPasswordReq {
    pub password: String,
}

#[derive(Deserialize)]
pub struct SaveHostTrustReq {
    pub kind: String,
    pub host: String,
    pub port: Option<i32>,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub pinned_cert_pem: String,
}

pub async fn get_my_preferences(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let prefs = state
        .storage
        .tokens_creds()
        .get_user_preferences(auth.user_id)
        .await?;
    Ok(Json(json!({ "preferences": prefs })))
}

pub async fn update_my_preferences(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(prefs): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    if !prefs.is_object() {
        return Err(ApiError::BadRequest(
            "preferences 必须为 JSON 对象".to_string(),
        ));
    }
    let updated = state
        .storage
        .tokens_creds()
        .update_user_preferences(auth.user_id, prefs)
        .await?;
    Ok(Json(json!({ "preferences": updated })))
}

pub async fn list_my_git_credentials(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let items = state
        .storage
        .tokens_creds()
        .list_git_credentials(auth.user_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn add_my_git_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveGitCredReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    if !matches!(req.kind.as_str(), "ssh_key" | "http_token" | "github") {
        return Err(ApiError::BadRequest(
            "kind 仅支持 ssh_key / http_token / github".to_string(),
        ));
    }
    // 修复原因：先生成固定主键 ID 并以同一 ID 作为 AES-GCM AAD 与表主键，彻底消除解密 AAD 错配。
    let id = Uuid::new_v4();
    let sealed = state
        .vault
        .encrypt_hex(id, CredentialScope::UserPersonal, &req.secret)?;
    let row = state
        .storage
        .tokens_creds()
        .upsert_git_credential_with_id(
            id,
            auth.user_id,
            &req.kind,
            req.label.trim(),
            req.host.trim(),
            req.username.trim(),
            req.public_key.trim(),
            &sealed,
            state.vault.key_version(),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_my_git_credential(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let ok = state
        .storage
        .tokens_creds()
        .delete_git_credential(auth.user_id, id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("Git 凭据不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn connect_github(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveGithubReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    if req.token.trim().is_empty() {
        return Err(ApiError::BadRequest("GitHub Token 不能为空".to_string()));
    }
    let sealed = state.vault.encrypt_hex(
        auth.user_id,
        CredentialScope::UserPersonal,
        req.token.trim(),
    )?;
    state
        .storage
        .tokens_creds()
        .set_user_github_token(auth.user_id, Some(&sealed))
        .await?;
    let prefs = json!({
        "github": {
            "connected": true,
            "username": req.username.trim(),
            "token_preview": mask_secret_preview(req.token.trim()),
        }
    });
    state
        .storage
        .tokens_creds()
        .update_user_preferences(auth.user_id, prefs.clone())
        .await?;
    Ok(Json(prefs))
}

pub async fn disconnect_github(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    state
        .storage
        .tokens_creds()
        .set_user_github_token(auth.user_id, None)
        .await?;
    state
        .storage
        .tokens_creds()
        .update_user_preferences(auth.user_id, json!({ "github": { "connected": false } }))
        .await?;
    Ok(Json(json!({ "connected": false })))
}

pub async fn reveal_api_token(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    // 禁止使用低权限 PAT 反查并提取其他高权限 PAT 明文（仅允许交互式 JWT 会话）。
    crate::authz::require_jwt_session(&auth)?;
    let sealed = state
        .storage
        .tokens_creds()
        .get_api_token_sealed(auth.user_id, id)
        .await?
        .ok_or_else(|| ApiError::NotFound("该 API Token 未保存密文副本或已吊销".to_string()))?;
    let plain = state.vault.decrypt_hex(
        id,
        CredentialScope::UserPersonal,
        state.vault.key_version(),
        &sealed,
    )?;
    Ok(Json(json!({ "id": id, "token": plain })))
}

pub async fn disable_platform_account(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(uid): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    if uid == auth.user_id {
        return Err(ApiError::BadRequest(
            "禁止禁用当前登录管理员账号".to_string(),
        ));
    }
    let ok = state
        .storage
        .tokens_creds()
        .set_user_active(uid, false)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("用户不存在".to_string()));
    }
    let revoked_sessions = state.storage.users().revoke_all_user_sessions(uid).await?;
    let revoked_tokens = state
        .storage
        .users()
        .revoke_all_user_api_tokens(uid)
        .await?;
    Ok(Json(json!({
        "user_id": uid,
        "is_active": false,
        "revoked_sessions": revoked_sessions,
        "revoked_tokens": revoked_tokens,
    })))
}

pub async fn enable_platform_account(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(uid): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let ok = state
        .storage
        .tokens_creds()
        .set_user_active(uid, true)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("用户不存在".to_string()));
    }
    Ok(Json(json!({ "user_id": uid, "is_active": true })))
}

pub async fn reset_account_password(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(uid): Path<Uuid>,
    Json(req): Json<ResetPasswordReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    if uid != auth.user_id {
        crate::authz::require_platform_admin(&auth)?;
    }
    flow_domain::validate_password_strength(&req.password).map_err(ApiError::BadRequest)?;
    let hash = hash_password(&req.password)?;
    let ok = state
        .storage
        .tokens_creds()
        .reset_user_password(uid, &hash)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("用户不存在".to_string()));
    }
    let _ = state.storage.users().revoke_all_user_sessions(uid).await?;
    let _ = state
        .storage
        .users()
        .revoke_all_user_api_tokens(uid)
        .await?;
    Ok(Json(json!({ "reset": true, "user_id": uid })))
}

pub async fn list_host_trust(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let items = state.storage.tokens_creds().list_host_trust().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn save_host_trust(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<SaveHostTrustReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    if !matches!(req.kind.as_str(), "ssh" | "https") {
        return Err(ApiError::BadRequest("kind 仅支持 ssh / https".to_string()));
    }
    let default_port = if req.kind == "ssh" { 22 } else { 443 };
    let row = state
        .storage
        .tokens_creds()
        .upsert_host_trust(
            &req.kind,
            req.host.trim(),
            req.port.unwrap_or(default_port),
            req.fingerprint.trim(),
            req.pinned_cert_pem.trim(),
            auth.user_id,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_host_trust(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let ok = state.storage.tokens_creds().delete_host_trust(id).await?;
    if !ok {
        return Err(ApiError::NotFound("主机记录不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Deserialize, Default)]
pub struct ListExecutorModelsQuery {
    pub project_id: Option<Uuid>,
}

pub async fn list_executor_models(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListExecutorModelsQuery>,
) -> Result<Json<Value>, ApiError> {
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
    let mut catalog = builtin_executor_catalog();
    let creds = state
        .storage
        .credentials()
        .list_visible_for_user(auth.user_id, effective_pid)
        .await
        .unwrap_or_default();
    let prefs = state
        .storage
        .tokens_creds()
        .get_user_preferences(auth.user_id)
        .await
        .unwrap_or(Value::Null);
    let exec_cfgs = state
        .storage
        .executor_configs()
        .list_visible_for_user(auth.user_id, effective_pid)
        .await
        .unwrap_or_default();
    for item in &mut catalog {
        if item.builtin && matches!(item.kind.as_str(), "native" | "mock") {
            item.configured = true;
            continue;
        }
        let matches_vault = creds.iter().find(|c| {
            c.name.eq_ignore_ascii_case(&item.id)
                || c.kind.eq_ignore_ascii_case(&item.id)
                || item
                    .required_env_keys
                    .iter()
                    .any(|ek| c.name.eq_ignore_ascii_case(ek))
        });
        if let Some(matched) = matches_vault {
            item.configured = true;
            item.credential_source = match matched.scope.as_str() {
                "user_personal" => "personal".to_string(),
                "project_shared" => "project_vault".to_string(),
                _ => "global_vault".to_string(),
            };
        } else if prefs
            .get("executor_models")
            .and_then(|v| v.get(&item.id))
            .is_some()
        {
            item.configured = true;
            item.credential_source = "user_preferences".to_string();
        } else if item
            .required_env_keys
            .iter()
            .any(|ek| std::env::var(ek).ok().is_some_and(|v| !v.trim().is_empty()))
        {
            item.configured = true;
            item.credential_source = "runtime_env".to_string();
        }
    }
    crate::routes::executor_configs::merge_configs_into_catalog(&mut catalog, &exec_cfgs);
    Ok(Json(json!({ "items": catalog })))
}
