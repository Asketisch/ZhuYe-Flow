#![deny(warnings)]
//! Wait / Approval 节点外部 HMAC-SHA256 签名回调路由（支持防重放时间窗与常量时间验签）。

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use chrono::Utc;
use flow_domain::{RbacAction, constant_time_eq, hmac_sha256_hex};
use flow_protocol::{FlowEvent, FlowEventCategory};
use flow_storage::EventBus;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

/// 回调签名允许的最大时钟偏移/重放窗口（秒）。
const CALLBACK_MAX_SKEW_SECS: i64 = 300;

/// 基于主密钥派生节点级 HMAC 回调密钥，避免额外落盘明文秘钥。
fn derive_node_callback_secret(state: &AppState, run_id: Uuid, node_id: &str) -> String {
    let material = format!("{run_id}:{node_id}:wait-callback");
    hmac_sha256_hex(state.config.jwt_secret.as_bytes(), material.as_bytes())
}

/// 签发指定 `(run_id, node_id)` 的回调签名示例头（需具备 Run 操作权限）。
pub async fn issue_callback_signature(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, node_id)): Path<(Uuid, String)>,
) -> Result<Json<Value>, ApiError> {
    let _run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let secret = derive_node_callback_secret(&state, run_id, &node_id);
    let ts = Utc::now().timestamp();
    Ok(Json(json!({
        "run_id": run_id,
        "node_id": node_id,
        "callback_path": format!("/api/v1/runs/{run_id}/callbacks/{node_id}"),
        "timestamp": ts,
        "expires_in_secs": CALLBACK_MAX_SKEW_SECS,
        "signing_secret": secret,
        "signature_header": "x-zhuye-flow-signature",
        "timestamp_header": "x-zhuye-flow-timestamp",
        "message_format": "<timestamp>.<raw_body>",
    })))
}

/// 接收外部系统的 HMAC-SHA256 签名回调并记录事件唤醒等待中的 Run。
pub async fn receive_signed_callback(
    State(state): State<AppState>,
    Path((run_id, node_id)): Path<(Uuid, String)>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let rate_key = format!("{run_id}:{node_id}");
    crate::auth_policy::enforce_public_rate_limit("run_callback", &headers, &rate_key)?;

    let ts_raw = headers
        .get("x-zhuye-flow-timestamp")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let sig_raw = headers
        .get("x-zhuye-flow-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let ts = ts_raw
        .parse::<i64>()
        .map_err(|_| ApiError::Unauthorized("回调时间戳缺失或非法".to_string()))?;
    let now = Utc::now().timestamp();
    if (now - ts).abs() > CALLBACK_MAX_SKEW_SECS {
        return Err(ApiError::Unauthorized(
            "回调签名已过期或时钟偏移超限".to_string(),
        ));
    }

    let secret = derive_node_callback_secret(&state, run_id, &node_id);
    let mut signed_msg = Vec::with_capacity(ts_raw.len() + 1 + raw_body.len());
    signed_msg.extend_from_slice(ts_raw.as_bytes());
    signed_msg.push(b'.');
    signed_msg.extend_from_slice(&raw_body);
    let expected = hmac_sha256_hex(secret.as_bytes(), &signed_msg);
    if !constant_time_eq(expected.as_bytes(), sig_raw.as_bytes()) {
        return Err(ApiError::Unauthorized("回调 HMAC 签名校验失败".to_string()));
    }

    let payload: Value = if raw_body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&raw_body)
            .map_err(|e| ApiError::BadRequest(format!("回调 JSON 解析失败: {e}")))?
    };

    let run = state
        .storage
        .runs()
        .get_by_id(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("目标 Run 不存在".to_string()))?;
    if matches!(
        run.status.as_str(),
        "succeeded" | "failed" | "cancelled" | "timed_out"
    ) {
        return Err(ApiError::Conflict(format!(
            "Run 已处于终态 `{}`，拒绝回调",
            run.status
        )));
    }

    let _ = state
        .storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            Some(node_id.clone()),
            FlowEventCategory::Control,
            "run.callback_received",
            json!({ "node_id": node_id, "payload": payload, "received_at": now }),
        ))
        .await;
    let _ = state.storage.event_bus().notify_run_queued().await;

    Ok(Json(json!({
        "accepted": true,
        "run_id": run_id,
        "node_id": node_id,
    })))
}
