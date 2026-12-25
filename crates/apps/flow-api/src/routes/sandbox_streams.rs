#![deny(warnings)]
//! Docker 沙箱实时控制台 SSE（logs/stats）与双向交互终端 WebSocket 路由。
//!
//! 所有容器流数据均经 PostgreSQL `sandbox_console_*` 表与 `LISTEN/NOTIFY` 由独占 `docker.sock` 的 Worker 中继。

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use flow_domain::RbacAction;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::sandbox_console::authorize_sbx;

#[derive(Deserialize)]
pub struct TerminalWsQuery {
    pub shell: Option<String>,
    pub cols: Option<i32>,
    pub rows: Option<i32>,
}

/// 流式消费沙箱容器实时日志或 Stats（经 Worker 控制台会话中继）。
pub async fn stream_sandbox_console(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, kind)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    let _row = authorize_sbx(&state, &auth, id, RbacAction::ReadProject).await?;
    if !matches!(kind.as_str(), "logs" | "stats") {
        return Err(ApiError::BadRequest("仅支持 logs / stats 流".to_string()));
    }
    let sess = state
        .storage
        .sandbox_console()
        .create_session(id, &kind, 120, 32, "/bin/sh", Some(auth.user_id))
        .await?;
    let _ = state.storage.event_bus().notify_console_io(sess.id).await;

    let st = state.storage.clone();
    let sid = sess.id;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(64);
    tokio::spawn(async move {
        let mut cursor = 0i64;
        let mut idle = 0u32;
        loop {
            if tx.is_closed() || idle > 150 {
                let _ = st
                    .sandbox_console()
                    .close_session(sid, "closed", None)
                    .await;
                let _ = st.event_bus().notify_console_io(sid).await;
                break;
            }
            if let Ok(frames) = st
                .sandbox_console()
                .list_frames_after(sid, cursor, &["stdout", "stderr"], 200)
                .await
                && !frames.is_empty()
            {
                idle = 0;
                let last = frames.last().unwrap().seq;
                cursor = cursor.max(last);
                let data = serde_json::to_string(&frames).unwrap_or_default();
                if tx
                    .send(Ok(Event::default().event("frames").data(data)))
                    .await
                    .is_err()
                {
                    let _ = st
                        .sandbox_console()
                        .close_session(sid, "closed", None)
                        .await;
                    let _ = st.event_bus().notify_console_io(sid).await;
                    break;
                }
                continue;
            }
            if st
                .sandbox_console()
                .get_session(sid)
                .await
                .ok()
                .flatten()
                .is_some_and(|s| matches!(s.status.as_str(), "closed" | "error"))
            {
                break;
            }
            if tx
                .send(Ok(Event::default().event("heartbeat").data("{}")))
                .await
                .is_err()
            {
                let _ = st
                    .sandbox_console()
                    .close_session(sid, "closed", None)
                    .await;
                let _ = st.event_bus().notify_console_io(sid).await;
                break;
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            idle += 1;
        }
    });
    let s = tokio_stream::wrappers::ReceiverStream::new(rx);
    Ok(Sse::new(s).keep_alive(KeepAlive::default()).into_response())
}

/// 升级为双向交互式终端 WebSocket（经 PG 会话帧中继至独占 `docker.sock` 的 Worker）。
pub async fn sandbox_terminal_ws(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<TerminalWsQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let _row = authorize_sbx(&state, &auth, id, RbacAction::TriggerAndOperateRun).await?;
    let shell = q.shell.unwrap_or_else(|| "/bin/sh".to_string());
    let sess = state
        .storage
        .sandbox_console()
        .create_session(
            id,
            "terminal",
            q.cols.unwrap_or(120).clamp(20, 400),
            q.rows.unwrap_or(32).clamp(5, 200),
            &shell,
            Some(auth.user_id),
        )
        .await?;
    let _ = state.storage.event_bus().notify_console_io(sess.id).await;
    let st = state.storage.clone();
    Ok(ws.on_upgrade(move |socket| run_terminal_ws(socket, st, sess.id)))
}

async fn run_terminal_ws(mut socket: WebSocket, st: flow_storage::PgStorage, sid: Uuid) {
    let mut cursor = 0i64;
    let mut tick = tokio::time::interval(Duration::from_millis(120));
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let _ = st.sandbox_console().push_frame(sid, "stdin", &txt).await;
                        let _ = st.event_bus().notify_console_io(sid).await;
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        let _ = st.sandbox_console().push_frame(sid, "control", "close").await;
                        let _ = st.sandbox_console().close_session(sid, "closed", None).await;
                        let _ = st.event_bus().notify_console_io(sid).await;
                        break;
                    }
                    _ => {}
                }
            }
            _ = tick.tick() => {
                if let Ok(frames) = st
                    .sandbox_console()
                    .list_frames_after(sid, cursor, &["stdout", "stderr"], 120)
                    .await
                {
                    for f in frames {
                        cursor = cursor.max(f.seq);
                        let payload = serde_json::json!({
                            "seq": f.seq,
                            "stream": f.direction,
                            "data": f.data
                        });
                        if socket.send(Message::Text(payload.to_string().into())).await.is_err() {
                            let _ = st.sandbox_console().push_frame(sid, "control", "close").await;
                            let _ = st.sandbox_console().close_session(sid, "closed", None).await;
                            let _ = st.event_bus().notify_console_io(sid).await;
                            return;
                        }
                    }
                }
                if st
                    .sandbox_console()
                    .get_session(sid)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|s| matches!(s.status.as_str(), "closed" | "error"))
                {
                    let _ = socket
                        .send(Message::Text(serde_json::json!({ "event": "closed" }).to_string().into()))
                        .await;
                    break;
                }
            }
        }
    }
}
