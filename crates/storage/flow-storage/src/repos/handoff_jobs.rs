//! 探索对话 ↔ SOP 工作区双向租约交接与助手提议过期仓储。

use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

/// 工作区交接租约记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceHandoffJobRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub source_kind: String,
    pub source_id: Uuid,
    pub target_kind: String,
    pub target_id: Option<Uuid>,
    pub sandbox_id: Option<Uuid>,
    pub lease_token: String,
    pub status: String,
    pub metadata_json: Value,
    pub expires_at: DateTime<Utc>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 双向工作区租约交接仓储。
#[derive(Clone)]
pub struct HandoffJobsRepo {
    pool: Pool,
}

impl HandoffJobsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 申请一条带独占租约令牌的工作区交接单（同一沙盒存在未过期活跃租约时拒绝并发写）。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_handoff(
        &self,
        project_id: Option<Uuid>,
        source_kind: &str,
        source_id: Uuid,
        target_kind: &str,
        target_id: Option<Uuid>,
        sandbox_id: Option<Uuid>,
        metadata_json: &Value,
        ttl_secs: i64,
        created_by: Option<Uuid>,
    ) -> Result<WorkspaceHandoffJobRow, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        // 先回收已过期租约，避免历史崩溃导致永久锁死；事务内禁止吞错以免触发 25P02。
        tx.execute(
            r#"
            UPDATE workspace_handoff_jobs
            SET status = 'expired', updated_at = NOW()
            WHERE status IN ('pending', 'active') AND expires_at < NOW()
            "#,
            &[],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        if let Some(sbx) = sandbox_id {
            let active_count: i64 = tx
                .query_one(
                    r#"
                    SELECT COUNT(*)::BIGINT
                    FROM workspace_handoff_jobs
                    WHERE sandbox_id = $1 AND status IN ('pending', 'active') AND expires_at >= NOW()
                    "#,
                    &[&sbx],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?
                .get(0);
            if active_count > 0 {
                return Err(StorageError::Conflict(format!(
                    "沙盒 {sbx} 当前正被活跃交接租约占用，请等待完成或先释放租约"
                )));
            }
        }

        let id = Uuid::new_v4();
        let lease_token = format!("hf_{}", Uuid::new_v4().simple());
        let expires_at = Utc::now() + Duration::seconds(ttl_secs.clamp(60, 86_400));
        let row = tx
            .query_one(
                r#"
                INSERT INTO workspace_handoff_jobs (
                    id, project_id, source_kind, source_id, target_kind, target_id,
                    sandbox_id, lease_token, status, metadata_json, expires_at, created_by
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'active',$9,$10,$11)
                RETURNING id, project_id, source_kind, source_id, target_kind, target_id,
                          sandbox_id, lease_token, status, metadata_json, expires_at,
                          created_by, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &source_kind,
                    &source_id,
                    &target_kind,
                    &target_id,
                    &sandbox_id,
                    &lease_token,
                    metadata_json,
                    &expires_at,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| {
                if e.as_db_error()
                    .is_some_and(|db| db.code().code() == "23505")
                {
                    StorageError::Conflict("沙盒当前正被活跃交接租约占用，请稍后重试".to_string())
                } else {
                    StorageError::Backend(e.to_string())
                }
            })?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(handoff_from_row(row))
    }

    /// 校验项目归属、租约令牌、活跃态与有效期后更新交接状态（`completed` / `released` / `failed`）。
    pub async fn finish_handoff(
        &self,
        project_id: Uuid,
        id: Uuid,
        lease_token: &str,
        status: &str,
    ) -> Result<WorkspaceHandoffJobRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE workspace_handoff_jobs
                SET status = $4, updated_at = NOW()
                WHERE id = $1
                  AND project_id = $2
                  AND lease_token = $3
                  AND status IN ('pending', 'active')
                  AND expires_at >= NOW()
                RETURNING id, project_id, source_kind, source_id, target_kind, target_id,
                          sandbox_id, lease_token, status, metadata_json, expires_at,
                          created_by, created_at, updated_at
                "#,
                &[&id, &project_id, &lease_token, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| {
                StorageError::Conflict(
                    "交接租约不存在、不属于该项目、已过期或令牌不匹配".to_string(),
                )
            })?;
        Ok(handoff_from_row(row))
    }

    /// 列出项目最近的交接单（自动把过期租约投影为 `expired`）。
    pub async fn list_for_project(
        &self,
        project_id: Uuid,
        limit: i64,
    ) -> Result<Vec<WorkspaceHandoffJobRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE workspace_handoff_jobs
                SET status = 'expired', updated_at = NOW()
                WHERE project_id = $1 AND status IN ('pending', 'active') AND expires_at < NOW()
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, source_kind, source_id, target_kind, target_id,
                       sandbox_id, lease_token, status, metadata_json, expires_at,
                       created_by, created_at, updated_at
                FROM workspace_handoff_jobs
                WHERE project_id = $1
                ORDER BY created_at DESC
                LIMIT $2
                "#,
                &[&project_id, &limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(handoff_from_row).collect())
    }

    /// 持久化 Run 创建时的路由角色指纹。
    pub async fn save_run_role_fingerprints(
        &self,
        run_id: Uuid,
        fingerprints: &Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET routing_role_fingerprints = $2 WHERE id = $1",
                &[&run_id, fingerprints],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 读取 Run 已记录的路由角色指纹。
    pub async fn get_run_role_fingerprints(&self, run_id: Uuid) -> Result<Value, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT routing_role_fingerprints FROM runs WHERE id = $1",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound(format!("run {run_id} 不存在")))?;
        Ok(row.get(0))
    }
}

fn handoff_from_row(r: tokio_postgres::Row) -> WorkspaceHandoffJobRow {
    WorkspaceHandoffJobRow {
        id: r.get(0),
        project_id: r.get(1),
        source_kind: r.get(2),
        source_id: r.get(3),
        target_kind: r.get(4),
        target_id: r.get(5),
        sandbox_id: r.get(6),
        lease_token: r.get(7),
        status: r.get(8),
        metadata_json: r.get(9),
        expires_at: r.get(10),
        created_by: r.get(11),
        created_at: r.get(12),
        updated_at: r.get(13),
    }
}
