//! Run 事件 WebSocket 实时通道。
//!
//! 与 SSE 事件流（`GET /runs/{id}/events`）共用同一事件总线与鉴权语义：
//! WebSocket 全双工连接适合前端双向观测场景（边接收事件边发送游标控制），
//! 客户端可发送 JSON 文本帧（如 `{"after_seq": 123}`）触发游标重置回放。

use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use flow_domain::RbacAction;
use flow_storage::{PgStorage, RunEventRow};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

#[derive(Deserialize)]
pub struct RunEventsWsQuery {
    pub after_seq: Option<i64>,
}

/// 升级为 WebSocket 连接并持续推送 Run 事件。
pub async fn stream_run_events_ws(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    axum::extract::Query(q): axum::extract::Query<RunEventsWsQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let storage = state.storage.clone();
    let initial_after = q.after_seq.unwrap_or(0).max(0);
    Ok(ws.on_upgrade(move |socket| async move {
        run_event_socket(socket, storage, run_id, initial_after).await;
    }))
}

/// 客户端下行控制帧：目前仅支持游标重置回放。
#[derive(Deserialize)]
struct WsClientFrame {
    after_seq: Option<i64>,
}

async fn run_event_socket(
    mut socket: WebSocket,
    storage: PgStorage,
    run_id: Uuid,
    initial_after: i64,
) {
    // 先回放存量事件，再经 LISTEN/NOTIFY 监听增量（与 SSE 共用同一回放泵）。
    let mut listener = match storage.event_bus().spawn_run_listener(run_id).await {
        Ok(l) => l,
        Err(_) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({ "error": "事件监听建立失败" })
                        .to_string()
                        .into(),
                ))
                .await;
            return;
        }
    };
    let mut pump = crate::routes::run_events_pump::RunEventPump::new(&storage, run_id, initial_after);
    for ev in pump.replay_initial().await {
        if send_event(&mut socket, &ev).await.is_err() {
            return;
        }
    }
    let mut tick = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! {
            // 客户端下行帧：支持游标重置（从指定序号重新回放）。
            frame = socket.recv() => {
                let Some(Ok(msg)) = frame else { return };
                if let Message::Text(text) = msg
                    && let Ok(parsed) = serde_json::from_str::<WsClientFrame>(&text)
                    && let Some(after) = parsed.after_seq
                {
                    pump.reset_cursor(after);
                    for ev in pump.replay_initial().await {
                        if send_event(&mut socket, &ev).await.is_err() {
                            return;
                        }
                    }
                }
            }
            _ = listener.recv() => {
                // NOTIFY 只携带触发信号，拉取游标之后的事件批次。
                for ev in pump.pump_increment().await {
                    if send_event(&mut socket, &ev).await.is_err() {
                        return;
                    }
                }
            }
            _ = tick.tick() => {
                // 保活探测帧；发送失败即连接已断开，退出循环回收资源。
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    return;
                }
                // Run 已终态且无新增事件时结束推送，让客户端走全量接口兜底。
                if pump.is_terminal().await {
                    let _ = socket
                        .send(Message::Text(
                            serde_json::json!({ "event": "run_finished", "last_seq": pump.cursor() })
                                .to_string()
                                .into(),
                        ))
                        .await;
                    return;
                }
            }
        }
    }
}

/// 序列化并推送单个事件帧。
async fn send_event(socket: &mut WebSocket, ev: &RunEventRow) -> Result<(), axum::Error> {
    let data = serde_json::to_string(ev).unwrap_or_default();
    socket.send(Message::Text(data.into())).await
}
