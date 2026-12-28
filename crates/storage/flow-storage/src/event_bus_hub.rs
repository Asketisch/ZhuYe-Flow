//! 单连接多路复用 PostgreSQL `LISTEN/NOTIFY` 分发中心（从 `event_bus.rs` 拆分以维持 ≤ 500 行预算）。

use futures::future::poll_fn;
use tokio::sync::broadcast;
use tokio_postgres::{AsyncMessage, NoTls};

use crate::StorageError;

enum HubCmd {
    Subscribe {
        channel: String,
        ack: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
}

/// 每个 `database_url` 共享的单连接多路复用 `LISTEN/NOTIFY` 分发中心。
///
/// 修复原因：此前每次调用 `spawn_channel_listener` 都会打开一条独立非池化 PG 连接且永不释放，
/// 极易耗尽 `max_connections`；改为单连接复用 + 断线重连 + 零订阅者自动 `UNLISTEN` 清理。
pub(crate) struct PgListenerHub {
    channels: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, broadcast::Sender<String>>>,
    >,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<HubCmd>,
}

impl PgListenerHub {
    pub(crate) fn for_url(database_url: &str) -> std::sync::Arc<Self> {
        static HUBS: std::sync::OnceLock<
            std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<PgListenerHub>>>,
        > = std::sync::OnceLock::new();
        let map = HUBS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
        let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(database_url) {
            return existing.clone();
        }
        let channels = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            broadcast::Sender<String>,
        >::new()));
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let hub = std::sync::Arc::new(Self {
            channels: channels.clone(),
            cmd_tx,
        });
        let url_owned = database_url.to_string();
        tokio::spawn(async move {
            run_hub_loop(url_owned, channels, cmd_rx).await;
        });
        guard.insert(database_url.to_string(), hub.clone());
        hub
    }

    pub(crate) async fn subscribe(
        &self,
        channel: &str,
    ) -> Result<broadcast::Receiver<String>, StorageError> {
        let clean = channel.replace('"', "");
        let rx = {
            let mut guard = self.channels.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(tx) = guard.get(&clean) {
                tx.subscribe()
            } else {
                let (tx, rx) = broadcast::channel(256);
                guard.insert(clean.clone(), tx);
                rx
            }
        };
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        self.cmd_tx
            .send(HubCmd::Subscribe {
                channel: clean,
                ack: ack_tx,
            })
            .map_err(|_| StorageError::Backend("LISTEN 分发中心已停止".to_string()))?;
        ack_rx
            .await
            .map_err(|_| StorageError::Backend("LISTEN 订阅确认通道已关闭".to_string()))?
            .map_err(StorageError::Backend)?;
        Ok(rx)
    }
}

async fn run_hub_loop(
    database_url: String,
    channels: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, broadcast::Sender<String>>>,
    >,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<HubCmd>,
) {
    let mut backoff_ms = 200u64;
    let mut ever_connected = false;
    let mut pending_cmds: Vec<HubCmd> = Vec::new();
    let mut sweep = tokio::time::interval(std::time::Duration::from_secs(10));
    sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let has_active = {
            let g = channels.lock().unwrap_or_else(|e| e.into_inner());
            g.values().any(|tx| tx.receiver_count() > 0)
        };
        if !has_active && pending_cmds.is_empty() {
            match cmd_rx.recv().await {
                Some(cmd) => pending_cmds.push(cmd),
                None => return,
            }
        }

        let (client, mut connection) = match tokio_postgres::connect(&database_url, NoTls).await {
            Ok(pair) => {
                backoff_ms = 200;
                pair
            }
            Err(err) => {
                let msg = format!("连接 LISTEN 失败: {err}");
                for HubCmd::Subscribe { ack, .. } in pending_cmds.drain(..) {
                    let _ = ack.send(Err(msg.clone()));
                }
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(2_000);
                continue;
            }
        };

        // 并发驱动 PG Connection 轮询，保证 client.batch_execute(LISTEN/UNLISTEN) 始终推进不死锁。
        let (notif_tx, mut notif_rx) = tokio::sync::mpsc::channel::<(String, String)>(512);
        let driver = tokio::spawn(async move {
            loop {
                match poll_fn(|cx| connection.poll_message(cx)).await {
                    Some(Ok(AsyncMessage::Notification(n))) => {
                        if notif_tx
                            .send((n.channel().to_string(), n.payload().to_string()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        tracing::debug!(error = %err, "PG LISTEN 复用连接中断，将自动重连");
                        break;
                    }
                    None => break,
                }
            }
        });

        let mut listened: std::collections::HashSet<String> = std::collections::HashSet::new();
        let active_names: Vec<String> = {
            let mut g = channels.lock().unwrap_or_else(|e| e.into_inner());
            g.retain(|_, tx| tx.receiver_count() > 0);
            g.keys().cloned().collect()
        };
        let mut conn_broken = false;
        let fresh_channels: std::collections::HashSet<&str> = pending_cmds
            .iter()
            .map(|HubCmd::Subscribe { channel, .. }| channel.as_str())
            .collect();
        for ch in active_names {
            let sql = format!("LISTEN \"{}\"", ch.replace('"', ""));
            if client.batch_execute(&sql).await.is_ok() {
                listened.insert(ch.clone());
                // 修复原因/依据：仅在既有 LISTEN 连接断开重连时广播 "0" 触发追赶；
                // 首次连接/当次新建订阅尚未完成 ack，不得向新订阅者注入虚假 seq=0。
                if ever_connected && !fresh_channels.contains(ch.as_str()) {
                    let g = channels.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(tx) = g.get(&ch) {
                        let _ = tx.send("0".to_string());
                    }
                }
            } else {
                conn_broken = true;
                break;
            }
        }
        for HubCmd::Subscribe { channel, ack } in pending_cmds.drain(..) {
            if conn_broken {
                let _ = ack.send(Err("LISTEN 连接建立后中断".to_string()));
                continue;
            }
            if listened.contains(&channel) {
                let _ = ack.send(Ok(()));
            } else {
                let sql = format!("LISTEN \"{}\"", channel.replace('"', ""));
                match client.batch_execute(&sql).await {
                    Ok(()) => {
                        listened.insert(channel);
                        let _ = ack.send(Ok(()));
                    }
                    Err(e) => {
                        conn_broken = true;
                        let _ = ack.send(Err(format!("LISTEN 执行失败: {e}")));
                    }
                }
            }
        }
        if conn_broken {
            driver.abort();
            continue;
        }
        ever_connected = true;

        loop {
            tokio::select! {
                maybe_cmd = cmd_rx.recv() => {
                    let Some(HubCmd::Subscribe { channel, ack }) = maybe_cmd else {
                        driver.abort();
                        return;
                    };
                    if listened.contains(&channel) {
                        let _ = ack.send(Ok(()));
                    } else {
                        let sql = format!("LISTEN \"{}\"", channel.replace('"', ""));
                        match client.batch_execute(&sql).await {
                            Ok(()) => {
                                listened.insert(channel);
                                let _ = ack.send(Ok(()));
                            }
                            Err(e) => {
                                let _ = ack.send(Err(format!("LISTEN 执行失败: {e}")));
                                break;
                            }
                        }
                    }
                }
                maybe_notif = notif_rx.recv() => {
                    let Some((ch, payload)) = maybe_notif else {
                        break;
                    };
                    let drop_ch = {
                        let mut g = channels.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(tx) = g.get(&ch) {
                            if tx.send(payload).is_err() {
                                g.remove(&ch);
                                true
                            } else {
                                false
                            }
                        } else {
                            true
                        }
                    };
                    if drop_ch && listened.remove(&ch) {
                        let sql = format!("UNLISTEN \"{}\"", ch.replace('"', ""));
                        if client.batch_execute(&sql).await.is_err() {
                            break;
                        }
                    }
                }
                _ = sweep.tick() => {
                    let stale: Vec<String> = {
                        let mut g = channels.lock().unwrap_or_else(|e| e.into_inner());
                        let dead: Vec<String> = g
                            .iter()
                            .filter(|(_, tx)| tx.receiver_count() == 0)
                            .map(|(k, _)| k.clone())
                            .collect();
                        for k in &dead {
                            g.remove(k);
                        }
                        dead
                    };
                    let mut failed = false;
                    for ch in stale {
                        if listened.remove(&ch) {
                            let sql = format!("UNLISTEN \"{}\"", ch.replace('"', ""));
                            if client.batch_execute(&sql).await.is_err() {
                                failed = true;
                                break;
                            }
                        }
                    }
                    if failed || listened.is_empty() {
                        break;
                    }
                }
            }
        }
        driver.abort();
        drop(client);
    }
}
