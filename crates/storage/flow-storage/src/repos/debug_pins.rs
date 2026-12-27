//! Pin Data 调试输出钉住与非破坏式 Checkpoint / Fork 仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

/// 调试输出钉住记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowPinRow {
    pub workflow_id: Uuid,
    pub user_id: Uuid,
    pub node_id: String,
    pub payload_json: Value,
    pub source_run_id: Option<Uuid>,
    pub is_trimmed: bool,
    pub size_bytes: i32,
    pub updated_at: DateTime<Utc>,
}

/// 运行检查点记录（去重后的不可变时间线节点）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunCheckpointRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub parent_checkpoint_id: Option<Uuid>,
    pub step: i32,
    pub source: String,
    pub node_id: Option<String>,
    pub variables_hash: String,
    pub completed_node_hashes_json: Value,
    pub metadata_json: Value,
    pub created_at: DateTime<Utc>,
}

/// Pin Data 与检查点持久化入口。
#[derive(Clone)]
pub struct DebugPinsRepo {
    pool: Pool,
}

impl DebugPinsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 列出指定用户在某工作流下的全部钉住节点输出。
    pub async fn list_pins(
        &self,
        workflow_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<WorkflowPinRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT workflow_id, user_id, node_id, payload_json,
                       source_run_id, is_trimmed, size_bytes, updated_at
                FROM workflow_pin_data
                WHERE workflow_id = $1 AND user_id = $2
                ORDER BY node_id ASC
                "#,
                &[&workflow_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(pin_from_row).collect())
    }

    /// 写入或覆盖某节点的 Pin Data（拒绝已截断数据或超大载荷）。
    pub async fn upsert_pin(
        &self,
        workflow_id: Uuid,
        user_id: Uuid,
        node_id: &str,
        payload_json: &Value,
        source_run_id: Option<Uuid>,
        is_trimmed: bool,
    ) -> Result<WorkflowPinRow, StorageError> {
        if is_trimmed {
            return Err(StorageError::InvalidInput(
                "已截断的输出不允许钉住为 Pin Data，以免污染下游解析".to_string(),
            ));
        }
        let encoded = serde_json::to_vec(payload_json)
            .map_err(|e| StorageError::InvalidInput(format!("Pin payload 序列化失败: {e}")))?;
        const MAX_PIN_BYTES: usize = 256 * 1024;
        if encoded.len() > MAX_PIN_BYTES {
            return Err(StorageError::InvalidInput(format!(
                "Pin Data 体积 {}B 超出上限 {}B",
                encoded.len(),
                MAX_PIN_BYTES
            )));
        }
        let size_bytes = encoded.len() as i32;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO workflow_pin_data (
                    workflow_id, user_id, node_id, payload_json,
                    source_run_id, is_trimmed, size_bytes, updated_at
                ) VALUES ($1,$2,$3,$4,$5,FALSE,$6,NOW())
                ON CONFLICT (workflow_id, user_id, node_id) DO UPDATE SET
                    payload_json = EXCLUDED.payload_json,
                    source_run_id = EXCLUDED.source_run_id,
                    is_trimmed = FALSE,
                    size_bytes = EXCLUDED.size_bytes,
                    updated_at = NOW()
                RETURNING workflow_id, user_id, node_id, payload_json,
                          source_run_id, is_trimmed, size_bytes, updated_at
                "#,
                &[
                    &workflow_id,
                    &user_id,
                    &node_id,
                    payload_json,
                    &source_run_id,
                    &size_bytes,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(pin_from_row(row))
    }

    /// 清除单个节点的 Pin Data。
    pub async fn delete_pin(
        &self,
        workflow_id: Uuid,
        user_id: Uuid,
        node_id: &str,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM workflow_pin_data WHERE workflow_id = $1 AND user_id = $2 AND node_id = $3",
                &[&workflow_id, &user_id, &node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    /// 登记去重后的状态 Blob 元数据（已存在则幂等跳过）。
    pub async fn upsert_state_blob(
        &self,
        blob_hash: &str,
        storage_uri: &str,
        size_bytes: i64,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO run_state_blobs (blob_hash, storage_uri, size_bytes)
                VALUES ($1,$2,$3)
                ON CONFLICT (blob_hash) DO NOTHING
                "#,
                &[&blob_hash, &storage_uri, &size_bytes],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 追加一条不可变运行检查点。
    #[allow(clippy::too_many_arguments)]
    pub async fn append_checkpoint(
        &self,
        run_id: Uuid,
        parent_checkpoint_id: Option<Uuid>,
        step: i32,
        source: &str,
        node_id: Option<&str>,
        variables_hash: &str,
        completed_node_hashes_json: &Value,
        metadata_json: &Value,
    ) -> Result<RunCheckpointRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO run_checkpoints (
                    id, run_id, parent_checkpoint_id, step, source, node_id,
                    variables_hash, completed_node_hashes_json, metadata_json
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
                RETURNING id, run_id, parent_checkpoint_id, step, source, node_id,
                          variables_hash, completed_node_hashes_json, metadata_json, created_at
                "#,
                &[
                    &id,
                    &run_id,
                    &parent_checkpoint_id,
                    &step,
                    &source,
                    &node_id,
                    &variables_hash,
                    completed_node_hashes_json,
                    metadata_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET checkpoint_seq = GREATEST(checkpoint_seq, $2) WHERE id = $1",
                &[&run_id, &step],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(checkpoint_from_row(row))
    }

    /// 按步骤升序读取某次 Run 的检查点历史。
    pub async fn list_checkpoints(
        &self,
        run_id: Uuid,
    ) -> Result<Vec<RunCheckpointRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, run_id, parent_checkpoint_id, step, source, node_id,
                       variables_hash, completed_node_hashes_json, metadata_json, created_at
                FROM run_checkpoints
                WHERE run_id = $1
                ORDER BY step ASC, created_at ASC
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(checkpoint_from_row).collect())
    }

    /// 标记新建 Run 的类型（`standard` / `single_node_debug` / `fork_replay`）与分叉来源。
    pub async fn mark_run_lineage(
        &self,
        run_id: Uuid,
        run_kind: &str,
        fork_from_run_id: Option<Uuid>,
        fork_from_node_id: Option<&str>,
        fork_from_attempt: Option<i32>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE runs
                SET run_kind = $2,
                    fork_from_run_id = $3,
                    fork_from_node_id = $4,
                    fork_from_attempt = $5
                WHERE id = $1
                "#,
                &[
                    &run_id,
                    &run_kind,
                    &fork_from_run_id,
                    &fork_from_node_id,
                    &fork_from_attempt,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 列出从指定 Run 分叉出的所有子分支 Run ID 与来源节点。
    pub async fn list_forks(
        &self,
        source_run_id: Uuid,
    ) -> Result<Vec<(Uuid, String, Option<String>, DateTime<Utc>)>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, status, fork_from_node_id, created_at
                FROM runs
                WHERE fork_from_run_id = $1
                ORDER BY created_at DESC
                "#,
                &[&source_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect())
    }
}

fn pin_from_row(r: tokio_postgres::Row) -> WorkflowPinRow {
    WorkflowPinRow {
        workflow_id: r.get(0),
        user_id: r.get(1),
        node_id: r.get(2),
        payload_json: r.get(3),
        source_run_id: r.get(4),
        is_trimmed: r.get(5),
        size_bytes: r.get(6),
        updated_at: r.get(7),
    }
}

fn checkpoint_from_row(r: tokio_postgres::Row) -> RunCheckpointRow {
    RunCheckpointRow {
        id: r.get(0),
        run_id: r.get(1),
        parent_checkpoint_id: r.get(2),
        step: r.get(3),
        source: r.get(4),
        node_id: r.get(5),
        variables_hash: r.get(6),
        completed_node_hashes_json: r.get(7),
        metadata_json: r.get(8),
        created_at: r.get(9),
    }
}
