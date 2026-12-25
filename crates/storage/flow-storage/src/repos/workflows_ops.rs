//! 工作流发布、历史修订恢复与安全删除扩展仓储。

use uuid::Uuid;

use crate::StorageError;
use crate::repos::workflows::{WorkflowRevisionRow, WorkflowRow, WorkflowsRepo};

impl WorkflowsRepo {
    /// 获取单条工作流修订记录。
    pub async fn get_revision(
        &self,
        workflow_id: Uuid,
        revision: i32,
    ) -> Result<Option<WorkflowRevisionRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_opt(
                "SELECT id, workflow_id, revision, source_toml, resolved_ir, summary, created_by, created_at FROM workflow_revisions WHERE workflow_id = $1 AND revision = $2",
                &[&workflow_id, &revision],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(r.map(|row| WorkflowRevisionRow {
            id: row.get("id"),
            workflow_id: row.get("workflow_id"),
            revision: row.get("revision"),
            source_toml: row.get("source_toml"),
            resolved_ir: row.get("resolved_ir"),
            summary: row.get("summary"),
            created_by: row.get("created_by"),
            created_at: row.get("created_at"),
        }))
    }

    /// 正式发布工作流（将当前版本标记为已发布基准版本）。
    pub async fn publish_workflow(&self, id: Uuid) -> Result<WorkflowRow, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                UPDATE workflows
                SET status = 'published',
                    published_revision = current_revision,
                    updated_at = NOW()
                WHERE id = $1
                RETURNING id, project_id, key, name, description, is_blueprint, extends_ref, status, current_revision, published_revision, source_toml, resolved_ir, created_by, created_at, updated_at, endpoint_name
                "#,
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        row.as_ref()
            .map(WorkflowRow::from_row)
            .ok_or_else(|| StorageError::NotFound("工作流不存在".to_string()))
    }

    /// 恢复工作流至指定历史修订版本并生成新版本号。
    pub async fn restore_revision(
        &self,
        workflow_id: Uuid,
        revision: i32,
        actor: Option<Uuid>,
    ) -> Result<WorkflowRow, StorageError> {
        let rev = self
            .get_revision(workflow_id, revision)
            .await?
            .ok_or_else(|| StorageError::NotFound("目标修订版本不存在".to_string()))?;
        let cur = self
            .get_by_id(workflow_id)
            .await?
            .ok_or_else(|| StorageError::NotFound("工作流不存在".to_string()))?;
        let ir: flow_protocol::WorkflowIr = serde_json::from_value(rev.resolved_ir)
            .map_err(|e| StorageError::Backend(format!("修订快照 IR 解析失败: {e}")))?;
        self.upsert_workflow(
            cur.project_id,
            cur.is_blueprint,
            cur.extends_ref.as_deref(),
            &rev.source_toml,
            &ir,
            actor,
            false,
        )
        .await
    }

    /// 安全删除工作流（事务行锁保护，存在活跃 Run、待处理审批或启用中的定时调度时拒绝）。
    pub async fn delete_workflow(&self, id: Uuid) -> Result<(), StorageError> {
        let mut client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = tx
            .query_opt(
                "SELECT is_blueprint FROM workflows WHERE id = $1 FOR UPDATE",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("工作流不存在".to_string()))?;
        let is_blueprint: bool = row.get("is_blueprint");
        if is_blueprint {
            return Err(StorageError::Conflict(
                "平台内置通用蓝图不允许删除".to_string(),
            ));
        }
        let has_active_runs: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM runs WHERE workflow_id = $1 AND status IN ('queued', 'running', 'paused', 'waiting_input', 'waiting_approval'))",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if has_active_runs {
            return Err(StorageError::Conflict(
                "该工作流仍有运行中或待审批的 Run，请先取消后再删除".to_string(),
            ));
        }
        let has_schedules: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM schedules WHERE workflow_id = $1 AND enabled = TRUE)",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if has_schedules {
            return Err(StorageError::Conflict(
                "该工作流仍绑定启用中的定时任务，请先停用或删除定时任务".to_string(),
            ));
        }
        tx.execute("DELETE FROM runs WHERE workflow_id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.execute("DELETE FROM workflows WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
