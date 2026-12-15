//! Run 事件回放泵：SSE 与 WebSocket 事件流共享的「存量回放 → NOTIFY 增量 →
//! 游标管理 → 终态检测」唯一实现。
//!
//! 此前该算法在 runs.rs（SSE）与 run_events_ws.rs（WS）各有一份手写副本，
//! 属于传输层之下的同一逻辑。泵只负责事件的抽取与游标推进；事件行的
//! 传输（含反压等待）由调用方完成——断流即整条流终止，无需跨批次恢复。

use flow_storage::{PgStorage, RunEventRow};
use uuid::Uuid;

const INITIAL_BATCH: i64 = 500;
const NOTIFY_BATCH: i64 = 200;

/// Run 事件泵。
pub struct RunEventPump<'a> {
    storage: &'a PgStorage,
    run_id: Uuid,
    cursor: i64,
}

impl<'a> RunEventPump<'a> {
    /// 从指定游标（通常为 0 或客户端 `after_seq`）构建泵。
    pub fn new(storage: &'a PgStorage, run_id: Uuid, after_seq: i64) -> Self {
        Self {
            storage,
            run_id,
            cursor: after_seq,
        }
    }

    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    /// 重置游标（客户端下行帧触发重放时使用）。
    pub fn reset_cursor(&mut self, after_seq: i64) {
        self.cursor = after_seq;
    }

    /// 回放存量事件（连接建立时调用一次），返回按序事件批次。
    pub async fn replay_initial(&mut self) -> Vec<RunEventRow> {
        self.take_batch(INITIAL_BATCH).await
    }

    /// NOTIFY 唤醒后拉取一轮增量事件。
    pub async fn pump_increment(&mut self) -> Vec<RunEventRow> {
        self.take_batch(NOTIFY_BATCH).await
    }

    /// 拉取游标之后的一批事件并推进游标。
    async fn take_batch(&mut self, limit: i64) -> Vec<RunEventRow> {
        let Ok(batch) = self
            .storage
            .runs()
            .list_events_after(self.run_id, self.cursor, limit)
            .await
        else {
            return Vec::new();
        };
        for ev in &batch {
            self.cursor = self.cursor.max(ev.seq);
        }
        batch
    }

    /// Run 是否已进入终态（SSE/WS 流据此收尾）。
    pub async fn is_terminal(&self) -> bool {
        matches!(
            self.storage.runs().get_by_id(self.run_id).await,
            Ok(Some(run)) if matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
        )
    }
}
