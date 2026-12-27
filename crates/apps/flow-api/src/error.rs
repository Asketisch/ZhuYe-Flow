#![deny(warnings)]
//! 控制面 API 统一错误模型与状态码映射。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use flow_domain::{InheritanceError, TemplateError, VaultError, WorkflowCodecError};
use flow_storage::StorageError;
use serde_json::json;

/// 控制面 HTTP 错误枚举。
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("未授权或凭证无效: {0}")]
    Unauthorized(String),
    #[error("权限不足: {0}")]
    Forbidden(String),
    #[error("资源不存在: {0}")]
    NotFound(String),
    #[error("状态或唯一性冲突: {0}")]
    Conflict(String),
    #[error("请求参数错误: {0}")]
    BadRequest(String),
    #[error("请求过于频繁: {0}")]
    TooManyRequests(String),
    #[error("功能暂未实现: {0}")]
    NotImplemented(String),
    #[error("内部服务错误: {0}")]
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, public_msg) = match &self {
            Self::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized", self.to_string()),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden", self.to_string()),
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", self.to_string()),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict", self.to_string()),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request", self.to_string()),
            Self::TooManyRequests(_) => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                self.to_string(),
            ),
            Self::NotImplemented(_) => (
                StatusCode::NOT_IMPLEMENTED,
                "not_implemented",
                self.to_string(),
            ),
            Self::Internal(detail) => {
                tracing::error!(error = %detail, "控制面内部错误（已对客户端脱敏）");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "内部服务错误，请查看服务端日志".to_string(),
                )
            }
        };
        let body = Json(json!({
            "error": public_msg,
            "code": code,
        }));
        (status, body).into_response()
    }
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::NotFound(m) => Self::NotFound(m),
            StorageError::Conflict(m) => Self::Conflict(m),
            StorageError::InvalidInput(m) => Self::BadRequest(m),
            StorageError::Backend(m) => Self::Internal(m),
        }
    }
}

impl From<WorkflowCodecError> for ApiError {
    fn from(err: WorkflowCodecError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<InheritanceError> for ApiError {
    fn from(err: InheritanceError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<TemplateError> for ApiError {
    fn from(err: TemplateError) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<VaultError> for ApiError {
    fn from(err: VaultError) -> Self {
        Self::Internal(err.to_string())
    }
}
