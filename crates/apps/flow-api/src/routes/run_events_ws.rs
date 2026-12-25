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
    let mut pump =
        crate::routes::run_events_pump::RunEventPump::new(&storage, run_id, initial_after);
    for ev in pump.replay_initial().await {
        if send_event(&mut socket, &ev).await.is_err() {
            return;
        }
    }
    let mut tick = tokio::time::interval(Duration::from_secs(15));
    let mut last_reset: Option<tokio::time::Instant> = None;
    let mut listener_closed = false;
    loop {
        tokio::select! {
            // 客户端下行帧：支持游标重置（限频防客户端反复全量回放打爆数据库）。
            frame = socket.recv() => {
                let Some(Ok(msg)) = frame else { return };
                if let Message::Text(text) = msg
                    && let Ok(parsed) = serde_json::from_str::<WsClientFrame>(&text)
                    && let Some(after) = parsed.after_seq
                {
                    let now = tokio::time::Instant::now();
                    if last_reset.is_some_and(|t| now.duration_since(t) < Duration::from_millis(500)) {
                        continue;
                    }
                    last_reset = Some(now);
                    pump.reset_cursor(after.max(0));
                    for ev in pump.replay_initial().await {
                        if send_event(&mut socket, &ev).await.is_err() {
                            return;
                        }
                    }
                }
            }
            recv_res = listener.recv(), if !listener_closed => {
                match recv_res {
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // NOTIFY 或突发滞后均触发按游标补拉，不丢事件。
                        for ev in pump.pump_increment().await {
                            if send_event(&mut socket, &ev).await.is_err() {
                                return;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        // 修复原因：监听通道关闭后不能在 select! 中反复立即就绪造成 100% CPU 死循环；
                        // 关闭该分支，改由定时 tick 继续兜底拉取直到终态或客户端断开。
                        listener_closed = true;
                    }
                }
            }
            _ = tick.tick() => {
                // 保活探测帧；发送失败即连接已断开，退出循环回收资源。
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    return;
                }
                // 先补拉可能尚未送达的尾事件，再判定终态发送 run_finished，避免丢最后一批事件。
                for ev in pump.pump_increment().await {
                    if send_event(&mut socket, &ev).await.is_err() {
                        return;
                    }
                }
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
