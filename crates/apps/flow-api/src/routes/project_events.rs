#![deny(warnings)]
//! 项目级实时变更通知 SSE 接口（基于 PostgreSQL `LISTEN/NOTIFY` 多路复用分发）。

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use flow_domain::RbacAction;
use serde_json::json;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

/// `GET /api/v1/projects/{id}/events`：订阅项目级轻量变更事件（triage/approvals/toolhub/runs/comments）。
pub async fn stream_project_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let mut rx = state
        .storage
        .event_bus()
        .spawn_project_listener(project_id)
        .await?;
    let (sse_tx, sse_rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(64);

    tokio::spawn(async move {
        let hello = SseEvent::default()
            .event("connected")
            .data(json!({ "project_id": project_id }).to_string());
        if sse_tx.send(Ok(hello)).await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                _ = sse_tx.closed() => break,
                msg = rx.recv() => match msg {
                    Ok(raw) => {
                        let ev_type = serde_json::from_str::<serde_json::Value>(&raw)
                            .ok()
                            .and_then(|v| v.get("event_type").and_then(|t| t.as_str()).map(ToString::to_string))
                            .unwrap_or_else(|| "project.updated".to_string());
                        let item = SseEvent::default().event(ev_type).data(raw);
                        if sse_tx.send(Ok(item)).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let sync_ev = SseEvent::default()
                            .event("project.resync")
                            .data(json!({ "project_id": project_id }).to_string());
                        if sse_tx.send(Ok(sync_ev)).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    let stream = ReceiverStream::new(sse_rx);
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// 向项目实时通道发送变更通知（尽力投递，失败仅记警告，绝不阻断主请求）。
pub async fn emit_project_event(
    state: &AppState,
    project_id: Uuid,
    event_type: &str,
    entity_id: Option<String>,
    payload: serde_json::Value,
) {
    if let Err(err) = state
        .storage
        .event_bus()
        .publish_project_event(project_id, event_type, entity_id.as_deref(), payload)
        .await
    {
        tracing::warn!(project_id = %project_id, event_type, error = %err, "广播项目实时事件失败");
    }
}
