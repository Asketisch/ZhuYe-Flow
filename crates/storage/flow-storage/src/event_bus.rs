//! 基于 PostgreSQL `run_events` 表与 `LISTEN/NOTIFY` 的实时事件总线。

use async_trait::async_trait;
use deadpool_postgres::Pool;
use flow_domain::redact_json_value;
use flow_protocol::FlowEvent;
use futures::future::poll_fn;
use tokio::sync::broadcast;
use tokio_postgres::{AsyncMessage, NoTls};
use uuid::Uuid;

use crate::{EventBus, StorageError};

/// `run_queued` 通知频道名（用于立即唤醒空闲 Worker）。
pub const RUN_QUEUED_CHANNEL: &str = "zhuye_flow_run_queued";
/// `sandbox_ops` 通知频道名（用于立即唤醒 Worker 处理常驻/销毁沙盒运维动作）。
pub const SANDBOX_OPS_CHANNEL: &str = "zhuye_flow_sandbox_ops";
/// `workspace_ops` 请求通知频道名（用于唤醒 Worker 处理工作区文件/Diff/终端/仓库探针请求）。
pub const WORKSPACE_OPS_CHANNEL: &str = "zhuye_flow_workspace_ops";
/// `workspace_ops` 完成回执频道名（用于唤醒等待中的控制面 API 请求）。
pub const WORKSPACE_OPS_DONE_CHANNEL: &str = "zhuye_flow_workspace_ops_done";
/// `sandbox_console` 交互帧通知频道名（用于双向中继容器终端/日志/指标）。
pub const CONSOLE_IO_CHANNEL: &str = "zhuye_flow_console_io";
/// `node_steer` 运行中引导通知频道名（唤醒 Worker 单槽引导信号）。
pub const NODE_STEER_CHANNEL: &str = "zhuye_flow_node_steer";

/// PostgreSQL 事件总线：先落库 `run_events`（含脱敏），再触发 `NOTIFY`。
#[derive(Clone)]
pub struct PgEventBus {
    pool: Pool,
    database_url: String,
}

impl std::fmt::Debug for PgEventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgEventBus").finish_non_exhaustive()
    }
}

impl PgEventBus {
    pub fn new(pool: Pool, database_url: String) -> Self {
        Self { pool, database_url }
    }

    async fn notify_raw(&self, channel: &str, payload: &str) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute("SELECT pg_notify($1, $2)", &[&channel, &payload])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 广播新任务入队信号，唤醒等待中的 Worker。
    pub async fn notify_run_queued(&self) -> Result<(), StorageError> {
        self.notify_raw(RUN_QUEUED_CHANNEL, "wake").await
    }

    /// 广播沙盒运维操作信号（建置/启停/重置/重启/重建/销毁），唤醒 Worker 执行物理编排。
    pub async fn notify_sandbox_ops(&self) -> Result<(), StorageError> {
        self.notify_raw(SANDBOX_OPS_CHANNEL, "wake").await
    }

    /// 广播工作区协同操作请求，立即唤醒执行面 Worker。
    pub async fn notify_workspace_ops(&self) -> Result<(), StorageError> {
        self.notify_raw(WORKSPACE_OPS_CHANNEL, "wake").await
    }

    /// 广播工作区协同操作完成通知，唤醒控制面挂起等待。
    pub async fn notify_workspace_op_done(&self, op_id: Uuid) -> Result<(), StorageError> {
        self.notify_raw(WORKSPACE_OPS_DONE_CHANNEL, &op_id.to_string())
            .await
    }

    /// 广播沙箱控制台 IO 帧通知（携带会话 ID）。
    pub async fn notify_console_io(&self, session_id: Uuid) -> Result<(), StorageError> {
        self.notify_raw(CONSOLE_IO_CHANNEL, &session_id.to_string())
            .await
    }

    /// 广播运行中节点引导信号（载荷 `run_id:node_id`）。
    pub async fn notify_node_steer(&self, run_id: Uuid, node_id: &str) -> Result<(), StorageError> {
        self.notify_raw(NODE_STEER_CHANNEL, &format!("{run_id}:{node_id}"))
            .await
    }

    /// 批量写入多条事件并仅触发一次 `NOTIFY`（降低流式 Token Delta 的 PG 写放大）。
    pub async fn publish_batch(&self, events: &[FlowEvent]) -> Result<(), StorageError> {
        if events.is_empty() {
            return Ok(());
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mut last_by_run = std::collections::BTreeMap::new();
        for event in events {
            let redacted_payload = strip_pg_nul(redact_json_value(&event.payload));
            let category = serde_json::to_value(event.category)
                .ok()
                .and_then(|v| v.as_str().map(ToString::to_string))
                .unwrap_or_else(|| "lifecycle".to_string());
            let row = tx
                .query_one(
                    r#"
                    INSERT INTO run_events (
                        run_id, node_id, category, event_type, payload, created_at,
                        attempt, span_id, parent_span_id, stream, truncated, full_output_uri
                    ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                    RETURNING seq
                    "#,
                    &[
                        &event.run_id,
                        &event.node_id,
                        &category,
                        &event.event_type,
                        &redacted_payload,
                        &event.timestamp,
                        &event.attempt,
                        &event.span_id,
                        &event.parent_span_id,
                        &event.stream,
                        &event.truncated,
                        &event.full_output_uri,
                    ],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            let seq: i64 = row.get(0);
            last_by_run.insert(event.run_id, seq);
        }
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        for (run_id, seq) in last_by_run {
            let channel = format!("run_event_{}", run_id.simple());
            let seq_str = seq.to_string();
            let _ = client
                .execute("SELECT pg_notify($1, $2)", &[&channel, &seq_str])
                .await;
        }
        Ok(())
    }

    /// 监听指定频道的原始通知载荷流（经共享多路复用 `PgListenerHub` 分发，杜绝单次订阅泄漏 PG 连接）。
    pub async fn spawn_channel_listener(
        database_url: &str,
        channel: &str,
    ) -> Result<broadcast::Receiver<String>, StorageError> {
        let hub = PgListenerHub::for_url(database_url);
        hub.subscribe(channel).await
    }

    /// 订阅指定 Run 的序列号通知（遇 `Lagged` 信号不中断流，改为唤醒调用方增量追赶）。
    pub async fn spawn_run_listener(
        &self,
        run_id: Uuid,
    ) -> Result<broadcast::Receiver<i64>, StorageError> {
        let channel = format!("run_event_{}", run_id.simple());
        let mut raw_rx = Self::spawn_channel_listener(&self.database_url, &channel).await?;
        let (tx, rx) = broadcast::channel(256);
        tokio::spawn(async move {
            loop {
                match raw_rx.recv().await {
                    Ok(payload) => {
                        if let Ok(seq) = payload.parse::<i64>()
                            && tx.send(seq).is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // 突发流溢出时发送 0 作为唤醒信号，由调用方按 last_seq 从 DB 补拉，绝不静默中断流。
                        if tx.send(0).is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Ok(rx)
    }

    /// 返回项目级实时事件的 PG NOTIFY 频道名（供前端 SSE 多面板订阅）。
    pub fn project_event_channel(project_id: Uuid) -> String {
        format!("proj_event_{}", project_id.simple())
    }

    /// 广播轻量级项目级变更通知（控制载荷 ≤ 7KB，客户端按事件类型刷新对应视图）。
    pub async fn publish_project_event(
        &self,
        project_id: Uuid,
        event_type: &str,
        entity_id: Option<&str>,
        payload: serde_json::Value,
    ) -> Result<(), StorageError> {
        let mut msg = serde_json::json!({
            "event_type": event_type,
            "project_id": project_id,
            "entity_id": entity_id,
            "ts": chrono::Utc::now().to_rfc3339(),
            "payload": payload,
        });
        let mut encoded = msg.to_string();
        if encoded.len() > 7000 {
            msg["payload"] = serde_json::json!({ "truncated": true });
            encoded = msg.to_string();
        }
        let channel = Self::project_event_channel(project_id);
        self.notify_raw(&channel, &encoded).await
    }

    /// 订阅指定项目的实时变更通知流。
    pub async fn spawn_project_listener(
        &self,
        project_id: Uuid,
    ) -> Result<broadcast::Receiver<String>, StorageError> {
        let channel = Self::project_event_channel(project_id);
        Self::spawn_channel_listener(&self.database_url, &channel).await
    }
}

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
struct PgListenerHub {
    channels: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, broadcast::Sender<String>>>,
    >,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<HubCmd>,
}

impl PgListenerHub {
    fn for_url(database_url: &str) -> std::sync::Arc<Self> {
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

    async fn subscribe(&self, channel: &str) -> Result<broadcast::Receiver<String>, StorageError> {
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

/// 递归剥离 PostgreSQL JSONB 禁止的 NUL (`\u{0000}`) 字符，防止单条异常输出打挂整批事件事务。
fn strip_pg_nul(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) if s.contains('\0') => {
            serde_json::Value::String(s.replace('\0', ""))
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(strip_pg_nul).collect())
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| (k.replace('\0', ""), strip_pg_nul(v)))
                .collect(),
        ),
        other => other,
    }
}

#[async_trait]
impl EventBus for PgEventBus {
    async fn publish(&self, event: &FlowEvent) -> Result<(), StorageError> {
        self.publish_batch(std::slice::from_ref(event)).await
    }
}
