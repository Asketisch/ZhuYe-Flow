#![deny(warnings)]
//! 用户认证（Argon2id + JWT + API Token `zf_pat_`）、RBAC 提取与会话管理接口。

use std::fmt::Write as _;

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::Json;
use axum::extract::{FromRequestParts, Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use chrono::{Duration, Utc};
use flow_domain::{PlatformRole, ProjectRole, RbacAction, check_project_permission};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

/// 从请求认证提取的当前操作人身份上下文。
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub platform_role: PlatformRole,
    pub token_project_id: Option<Uuid>,
    pub token_scopes: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JwtClaims {
    sub: String,
    email: String,
    name: String,
    role: String,
    exp: usize,
    iat: usize,
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let raw = Sha256::digest(bytes);
    let mut hex = String::with_capacity(raw.len() * 2);
    for b in raw.as_slice() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub(crate) fn hash_password(password: &str) -> Result<String, ApiError> {
    let entropy = Uuid::new_v4();
    let salt = SaltString::encode_b64(entropy.as_bytes())
        .map_err(|e| ApiError::Internal(format!("生成盐值失败: {e}")))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| ApiError::Internal(format!("口令哈希失败: {e}")))
}

/// 供 `zhuye-flow bootstrap-admin` CLI 复用的口令哈希入口。
pub fn hash_password_for_cli(password: &str) -> Result<String, ApiError> {
    hash_password(password)
}

fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn issue_access_jwt(
    secret: &str,
    user: &flow_storage::UserRow,
    ttl_hours: i64,
) -> Result<String, ApiError> {
    let now = Utc::now();
    let exp = (now + Duration::hours(ttl_hours)).timestamp() as usize;
    let claims = JwtClaims {
        sub: user.id.to_string(),
        email: user.email.clone(),
        name: user.display_name.clone(),
        role: user.platform_role.clone(),
        exp,
        iat: now.timestamp() as usize,
    };
    jsonwebtoken::encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|e| ApiError::Internal(format!("签发 JWT 失败: {e}")))
}

fn parse_platform_role(raw: &str) -> PlatformRole {
    match raw {
        "platform_admin" => PlatformRole::PlatformAdmin,
        _ => PlatformRole::User,
    }
}

pub(crate) fn parse_project_role(raw: &str) -> Option<ProjectRole> {
    match raw {
        "owner" => Some(ProjectRole::Owner),
        "maintainer" => Some(ProjectRole::Maintainer),
        "operator" => Some(ProjectRole::Operator),
        "viewer" => Some(ProjectRole::Viewer),
        _ => None,
    }
}

/// 校验当前用户在指定项目下是否拥有对应操作权限。
pub(crate) async fn require_project_permission(
    state: &AppState,
    auth: &AuthUser,
    project_id: Uuid,
    action: RbacAction,
) -> Result<(), ApiError> {
    crate::authz::check_pat_constraints(auth, project_id, action)?;
    if auth.platform_role == PlatformRole::PlatformAdmin {
        return Ok(());
    }
    let member_role = state
        .storage
        .projects()
        .get_member_role(project_id, auth.user_id)
        .await?
        .and_then(|r| parse_project_role(&r));
    if check_project_permission(auth.platform_role, member_role, action) {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "当前项目角色无权执行此操作".to_string(),
        ))
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let bearer = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| {
                s.strip_prefix("Bearer ")
                    .map(str::trim)
                    .map(ToString::to_string)
            })
            .filter(|t| !t.is_empty());

        let token = if let Some(t) = bearer {
            t
        } else if let Some(cookie_tok) =
            crate::authz::read_cookie(&parts.headers, crate::authz::ACCESS_COOKIE_NAME)
        {
            cookie_tok
        } else if crate::authz::is_ws_handshake_path(parts.uri.path(), &parts.headers) {
            let Query(q) = Query::<TokenQuery>::from_request_parts(parts, state)
                .await
                .unwrap_or(Query(TokenQuery { token: None }));
            q.token
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ApiError::Unauthorized("缺少访问凭证".to_string()))?
        } else {
            return Err(ApiError::Unauthorized("缺少访问凭证".to_string()));
        };

        if token.starts_with("zf_pat_") {
            let hash = sha256_hex(token.as_bytes());
            let pat = state
                .storage
                .users()
                .find_active_api_token(&hash)
                .await?
                .ok_or_else(|| ApiError::Unauthorized("API Token 无效或已吊销".to_string()))?;
            let user = state
                .storage
                .users()
                .find_by_id(pat.user_id)
                .await?
                .ok_or_else(|| ApiError::Unauthorized("关联用户不存在".to_string()))?;
            if !user.is_active {
                return Err(ApiError::Unauthorized("账号已被禁用".to_string()));
            }
            let scopes: Vec<String> = pat
                .scopes
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            return Ok(AuthUser {
                user_id: user.id,
                email: user.email,
                display_name: user.display_name,
                platform_role: parse_platform_role(&user.platform_role),
                token_project_id: pat.project_id,
                token_scopes: Some(scopes),
            });
        }

        let decoded = jsonwebtoken::decode::<JwtClaims>(
            &token,
            &DecodingKey::from_secret(state.config.jwt_secret.as_bytes()),
            &Validation::default(),
        )
        .map_err(|_| ApiError::Unauthorized("访问令牌无效或已过期".to_string()))?;

        let user_id = Uuid::parse_str(&decoded.claims.sub)
            .map_err(|_| ApiError::Unauthorized("令牌主体非法".to_string()))?;
        // 回表校验实时启用状态与最新平台角色，确保禁用账号与角色调整立即生效。
        let user = state
            .storage
            .users()
            .find_by_id(user_id)
            .await?
            .ok_or_else(|| ApiError::Unauthorized("关联用户不存在".to_string()))?;
        if !user.is_active {
            return Err(ApiError::Unauthorized("账号已被禁用".to_string()));
        }

        Ok(AuthUser {
            user_id: user.id,
            email: user.email,
            display_name: user.display_name,
            platform_role: parse_platform_role(&user.platform_role),
            token_project_id: None,
            token_scopes: None,
        })
    }
}

#[derive(Deserialize)]
pub struct RegisterReq {
    pub email: String,
    pub display_name: String,
    pub password: String,
}

#[derive(Deserialize)]
pub struct LoginReq {
    pub email: String,
    pub password: String,
}

#[derive(Deserialize, Default)]
pub struct RefreshReq {
    #[serde(default)]
    pub refresh_token: String,
}

#[derive(Deserialize)]
pub struct CreateApiTokenReq {
    pub name: String,
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

async fn issue_session_pair_resp(
    state: &AppState,
    user: &flow_storage::UserRow,
) -> Result<(axum::http::HeaderMap, Json<serde_json::Value>), ApiError> {
    let access_token = issue_access_jwt(&state.config.jwt_secret, user, 12)?;
    let refresh_plain = format!(
        "zf_rt_{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let refresh_hash = sha256_hex(refresh_plain.as_bytes());
    let expires_at = Utc::now() + Duration::days(30);
    state
        .storage
        .users()
        .create_session(user.id, &refresh_hash, expires_at)
        .await?;

    let mut headers = axum::http::HeaderMap::new();
    crate::authz::attach_session_cookies(
        &mut headers,
        &access_token,
        &refresh_plain,
        12 * 3600,
        30 * 24 * 3600,
    );
    Ok((
        headers,
        Json(serde_json::json!({
            "access_token": access_token,
            "refresh_token": refresh_plain,
            "user": {
                "id": user.id,
                "email": user.email,
                "display_name": user.display_name,
                "platform_role": user.platform_role,
            }
        })),
    ))
}

pub async fn register(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<RegisterReq>,
) -> Result<(axum::http::HeaderMap, Json<serde_json::Value>), ApiError> {
    crate::auth_policy::enforce_auth_rate_limit("register", &headers, Some(&req.email))?;
    if !crate::auth_policy::is_signup_allowed() {
        return Err(ApiError::Forbidden(
            "当前实例已关闭自助注册，请联系管理员创建账号".to_string(),
        ));
    }
    if req.email.trim().is_empty() {
        return Err(ApiError::BadRequest("邮箱不能为空".to_string()));
    }
    flow_domain::validate_password_strength(&req.password).map_err(ApiError::BadRequest)?;
    let pw_hash = hash_password(&req.password)?;
    let user = state
        .storage
        .users()
        .create_user_serialized(req.email.trim(), req.display_name.trim(), &pw_hash, true)
        .await?;
    issue_session_pair_resp(&state, &user).await
}

/// 账号不存在时用于恒定时间占位验密的固定 Argon2id 哈希（消除邮箱枚举时间侧信道）。
const DUMMY_PASSWORD_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHR2YWx1ZQ$4m5h4lR9eH1y0jB7dL1N4xM3J9vM2qF7W0P5v6y9E8A";

pub async fn login(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(req): Json<LoginReq>,
) -> Result<(axum::http::HeaderMap, Json<serde_json::Value>), ApiError> {
    crate::auth_policy::enforce_auth_rate_limit("login", &headers, Some(&req.email))?;
    let Some(user) = state
        .storage
        .users()
        .find_by_email(req.email.trim())
        .await?
    else {
        let _ = verify_password(&req.password, DUMMY_PASSWORD_HASH);
        return Err(ApiError::Unauthorized("邮箱或密码错误".to_string()));
    };
    if !user.is_active || !verify_password(&req.password, &user.password_hash) {
        return Err(ApiError::Unauthorized("邮箱或密码错误".to_string()));
    }
    issue_session_pair_resp(&state, &user).await
}

pub async fn refresh(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    req: Option<Json<RefreshReq>>,
) -> Result<(axum::http::HeaderMap, Json<serde_json::Value>), ApiError> {
    crate::auth_policy::enforce_auth_rate_limit("refresh", &headers, None)?;
    let raw_rt = req
        .map(|Json(r)| r.refresh_token)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| crate::authz::read_cookie(&headers, crate::authz::REFRESH_COOKIE_NAME))
        .ok_or_else(|| ApiError::Unauthorized("缺少 Refresh Token".to_string()))?;
    let hash = sha256_hex(raw_rt.as_bytes());
    let (_sess_id, user_id) = state
        .storage
        .users()
        .consume_active_session_user(&hash)
        .await?
        .ok_or_else(|| ApiError::Unauthorized("Refresh Token 无效或已失效".to_string()))?;
    let user = state
        .storage
        .users()
        .find_by_id(user_id)
        .await?
        .ok_or_else(|| ApiError::Unauthorized("用户不存在".to_string()))?;
    if !user.is_active {
        return Err(ApiError::Unauthorized("账号已被禁用".to_string()));
    }
    issue_session_pair_resp(&state, &user).await
}

pub async fn logout(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    req: Option<Json<RefreshReq>>,
) -> Result<(axum::http::HeaderMap, Json<serde_json::Value>), ApiError> {
    let raw_rt = req
        .map(|Json(r)| r.refresh_token)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| crate::authz::read_cookie(&headers, crate::authz::REFRESH_COOKIE_NAME));
    if let Some(rt) = raw_rt {
        let hash = sha256_hex(rt.as_bytes());
        state.storage.users().revoke_session_by_hash(&hash).await?;
    }
    let mut resp_headers = axum::http::HeaderMap::new();
    crate::authz::clear_session_cookies(&mut resp_headers);
    Ok((resp_headers, Json(serde_json::json!({ "ok": true }))))
}

pub async fn me(auth: AuthUser) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "id": auth.user_id,
        "email": auth.email,
        "display_name": auth.display_name,
        "platform_role": match auth.platform_role {
            PlatformRole::PlatformAdmin => "platform_admin",
            PlatformRole::User => "user",
        }
    }))
}

pub async fn list_api_tokens(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let tokens = state
        .storage
        .users()
        .list_user_api_tokens(auth.user_id)
        .await?;
    Ok(Json(serde_json::json!({ "items": tokens })))
}

pub async fn create_api_token(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateApiTokenReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::TriggerAndOperateRun).await?;
    }
    let scopes = if req.scopes.is_empty() {
        vec!["read".to_string()]
    } else {
        req.scopes
    };
    let plain = format!("zf_pat_{}", Uuid::new_v4().simple());
    let prefix = plain[..12].to_string();
    let hash = sha256_hex(plain.as_bytes());
    let row = state
        .storage
        .users()
        .create_api_token(
            auth.user_id,
            req.project_id,
            req.name.trim(),
            &prefix,
            &hash,
            serde_json::json!(scopes),
        )
        .await?;
    if let Ok(sealed) =
        state
            .vault
            .encrypt_hex(row.id, flow_protocol::CredentialScope::UserPersonal, &plain)
    {
        let _ = state
            .storage
            .tokens_creds()
            .set_api_token_sealed(row.id, "", &sealed)
            .await;
    }
    Ok(Json(serde_json::json!({
        "token": plain,
        "record": row,
    })))
}

pub async fn revoke_api_token(
    State(state): State<AppState>,
    auth: AuthUser,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let ok = state
        .storage
        .users()
        .revoke_api_token(auth.user_id, id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("API Token 不存在或已吊销".to_string()));
    }
    Ok(Json(serde_json::json!({ "revoked": true })))
}
