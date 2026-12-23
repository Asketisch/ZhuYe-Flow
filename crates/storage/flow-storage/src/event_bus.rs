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
            let redacted_payload = redact_json_value(&event.payload);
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

    /// 监听指定频道的原始通知载荷流（适用于 Run 实时事件和 Worker 唤醒）。
    pub async fn spawn_channel_listener(
        database_url: &str,
        channel: &str,
    ) -> Result<broadcast::Receiver<String>, StorageError> {
        let (client, mut connection) = tokio_postgres::connect(database_url, NoTls)
            .await
            .map_err(|e| StorageError::Backend(format!("连接 LISTEN 失败: {e}")))?;
        let (tx, rx) = broadcast::channel(256);

        let chan = channel.to_string();
        let handle = tokio::spawn(async move {
            loop {
                match poll_fn(|cx| connection.poll_message(cx)).await {
                    Some(Ok(AsyncMessage::Notification(n))) => {
                        if n.channel() == chan {
                            let _ = tx.send(n.payload().to_string());
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        tracing::debug!(error = %err, "PG LISTEN 连接中断");
                        break;
                    }
                    None => break,
                }
            }
        });

        let listen_sql = format!("LISTEN \"{}\"", channel.replace('"', ""));
        if let Err(err) = client.batch_execute(&listen_sql).await {
            handle.abort();
            return Err(StorageError::Backend(format!("LISTEN 执行失败: {err}")));
        }

        // 将 client 生命周期绑定到后台接收任务（当全部 receiver 关闭后自然释放）
        tokio::spawn(async move {
            let _client = client;
            let _ = handle.await;
        });

        Ok(rx)
    }

    /// 订阅指定 Run 的序列号通知。
    pub async fn spawn_run_listener(
        &self,
        run_id: Uuid,
    ) -> Result<broadcast::Receiver<i64>, StorageError> {
        let channel = format!("run_event_{}", run_id.simple());
        let mut raw_rx = Self::spawn_channel_listener(&self.database_url, &channel).await?;
        let (tx, rx) = broadcast::channel(256);
        tokio::spawn(async move {
            while let Ok(payload) = raw_rx.recv().await {
                if let Ok(seq) = payload.parse::<i64>()
                    && tx.send(seq).is_err()
                {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

#[async_trait]
impl EventBus for PgEventBus {
    async fn publish(&self, event: &FlowEvent) -> Result<(), StorageError> {
        self.publish_batch(std::slice::from_ref(event)).await
    }
}
