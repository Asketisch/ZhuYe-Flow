#![deny(warnings)]
//! 统一授权守卫、PAT 作用域映射、HttpOnly Cookie 辅助与短期预览 Ticket 签发校验。

use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use flow_domain::{PlatformRole, RbacAction, pat_scope_allows};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;

pub const ACCESS_COOKIE_NAME: &str = "zf_access_token";
pub const REFRESH_COOKIE_NAME: &str = "zf_refresh_token";

/// 判定当前是否要求 `PlatformAdmin`（PAT 必须为全局无项目绑定且含 `admin`/`*` 作用域）。
pub(crate) fn require_platform_admin(auth: &AuthUser) -> Result<(), ApiError> {
    if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("仅平台管理员可执行此操作".to_string()));
    }
    if auth.token_project_id.is_some() {
        return Err(ApiError::Forbidden(
            "项目作用域 API Token 禁止执行平台级管理操作".to_string(),
        ));
    }
    if !pat_scope_allows(auth.token_scopes.as_deref(), "admin") {
        return Err(ApiError::Forbidden(
            "当前 API Token 缺少管理员权限范围".to_string(),
        ));
    }
    Ok(())
}

/// 强制要求交互式 JWT 会话，禁止使用 PAT 自举管理 API Token 或修改账户安全设置。
pub(crate) fn require_jwt_session(auth: &AuthUser) -> Result<(), ApiError> {
    if auth.token_scopes.is_some() {
        return Err(ApiError::Forbidden(
            "此安全敏感操作仅支持交互式登录会话，禁止通过 API Token 调用".to_string(),
        ));
    }
    Ok(())
}

/// 校验用户提交的 `variables_patch` 不含内部保留前缀 `_` 键，防止注入 `_manager_report_cache_uri` 等系统变量。
pub(crate) fn reject_reserved_variable_keys(
    patch: Option<&std::collections::BTreeMap<String, serde_json::Value>>,
) -> Result<(), ApiError> {
    if let Some(map) = patch {
        for key in map.keys() {
            if key.starts_with('_') {
                return Err(ApiError::BadRequest(format!(
                    "禁止通过 variables_patch 修改系统保留变量 `{key}`"
                )));
            }
        }
    }
    Ok(())
}

/// 将 `RbacAction` 映射为最小 PAT scope 字符串。
pub(crate) fn rbac_action_scope(action: RbacAction) -> &'static str {
    match action {
        RbacAction::ReadProject => "read",
        RbacAction::TriggerAndOperateRun => "runs:write",
        RbacAction::DecideApproval => "approvals:write",
        RbacAction::EditWorkflowAndCatalog => "workflows:write",
        RbacAction::ManageProjectMembers => "members:write",
        RbacAction::ManageProjectCredentials => "credentials:write",
    }
}

/// 校验项目级或全局级资源权限（`project_id = None` 一律要求平台管理员）。
pub(crate) async fn require_project_or_admin(
    state: &AppState,
    auth: &AuthUser,
    project_id: Option<Uuid>,
    action: RbacAction,
) -> Result<(), ApiError> {
    match project_id {
        Some(pid) => crate::auth::require_project_permission(state, auth, pid, action).await,
        None => require_platform_admin(auth),
    }
}

/// 校验当前请求对指定 `project_id` 是否满足 PAT 的项目边界与 scope 约束。
pub(crate) fn check_pat_constraints(
    auth: &AuthUser,
    project_id: Uuid,
    action: RbacAction,
) -> Result<(), ApiError> {
    if let Some(bound_pid) = auth.token_project_id
        && bound_pid != project_id
    {
        return Err(ApiError::Forbidden(
            "当前 API Token 仅限访问其绑定的项目".to_string(),
        ));
    }
    let scope_needed = rbac_action_scope(action);
    if !pat_scope_allows(auth.token_scopes.as_deref(), scope_needed) {
        return Err(ApiError::Forbidden(format!(
            "当前 API Token 缺少所需权限范围 `{scope_needed}`"
        )));
    }
    Ok(())
}

/// 从请求 `Cookie` 头提取指定 Cookie 值。
pub(crate) fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn cookie_secure_flag() -> &'static str {
    if matches!(
        std::env::var("ZHUYE_FLOW_COOKIE_SECURE").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE")
    ) {
        "; Secure"
    } else {
        ""
    }
}

/// 向响应头写入 `HttpOnly; SameSite=Lax` 访问令牌与刷新令牌 Cookie。
pub(crate) fn attach_session_cookies(
    headers: &mut HeaderMap,
    access_token: &str,
    refresh_token: &str,
    access_ttl_secs: i64,
    refresh_ttl_secs: i64,
) {
    let secure = cookie_secure_flag();
    let access = format!(
        "{ACCESS_COOKIE_NAME}={access_token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={access_ttl_secs}{secure}"
    );
    let refresh = format!(
        "{REFRESH_COOKIE_NAME}={refresh_token}; Path=/api/v1/auth; HttpOnly; SameSite=Lax; Max-Age={refresh_ttl_secs}{secure}"
    );
    if let Ok(v) = HeaderValue::from_str(&access) {
        headers.append(SET_COOKIE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&refresh) {
        headers.append(SET_COOKIE, v);
    }
}

/// 清除会话 Cookie（退出登录时调用）。
pub(crate) fn clear_session_cookies(headers: &mut HeaderMap) {
    let secure = cookie_secure_flag();
    for (name, path) in [
        (ACCESS_COOKIE_NAME, "/"),
        (REFRESH_COOKIE_NAME, "/api/v1/auth"),
    ] {
        let val = format!("{name}=; Path={path}; HttpOnly; SameSite=Lax; Max-Age=0{secure}");
        if let Ok(v) = HeaderValue::from_str(&val) {
            headers.append(SET_COOKIE, v);
        }
    }
}

/// 判断请求是否属于允许 query `?token=` 的 WebSocket 握手请求（必须同时携带 `Upgrade: websocket` 头）。
pub(crate) fn is_ws_handshake_path(path: &str, headers: &HeaderMap) -> bool {
    let is_upgrade = headers
        .get(axum::http::header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if !is_upgrade {
        return false;
    }
    !path.contains("/preview/site/")
        && (path.ends_with("/ws")
            || path.ends_with("/terminal")
            || path.contains("/console/ws")
            || path.contains("/events/ws"))
}
