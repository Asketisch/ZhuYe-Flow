//! 通用子工作流异步挂起与唤醒协调仓储（`subflow_invocations`）。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// `subflow_invocations` 单行记录 DTO。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubflowInvocationRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub parent_run_id: Uuid,
    pub parent_node_id: String,
    pub parent_attempt: i32,
    pub source_kind: String,
    pub child_workflow_key: String,
    pub child_version_pin: Option<i32>,
    pub child_run_id: Uuid,
    pub wait_and_resume: bool,
    pub on_failure: String,
    pub sandbox_policy: String,
    pub output_mapping: Value,
    pub status: String,
    pub result_summary: Option<Value>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// 创建子工作流调用关联记录的参数。
pub struct NewSubflowInvocationParams<'a> {
    pub project_id: Option<Uuid>,
    pub parent_run_id: Uuid,
    pub parent_node_id: &'a str,
    pub parent_attempt: i32,
    pub source_kind: &'a str,
    pub child_workflow_key: &'a str,
    pub child_version_pin: Option<i32>,
    pub child_run_id: Uuid,
    pub wait_and_resume: bool,
    pub on_failure: &'a str,
    pub sandbox_policy: &'a str,
    pub output_mapping: Value,
}

fn map_row(row: &Row) -> SubflowInvocationRow {
    SubflowInvocationRow {
        id: row.get("id"),
        project_id: row.get("project_id"),
        parent_run_id: row.get("parent_run_id"),
        parent_node_id: row.get("parent_node_id"),
        parent_attempt: row.get("parent_attempt"),
        source_kind: row.get("source_kind"),
        child_workflow_key: row.get("child_workflow_key"),
        child_version_pin: row.get("child_version_pin"),
        child_run_id: row.get("child_run_id"),
        wait_and_resume: row.get("wait_and_resume"),
        on_failure: row.get("on_failure"),
        sandbox_policy: row.get("sandbox_policy"),
        output_mapping: row.get("output_mapping"),
        status: row.get("status"),
        result_summary: row.get("result_summary"),
        error_message: row.get("error_message"),
        created_at: row.get("created_at"),
        resolved_at: row.get("resolved_at"),
        updated_at: row.get("updated_at"),
    }
}

/// 通用子工作流调用关联仓储。
#[derive(Clone)]
pub struct SubflowInvocationsRepo {
    pool: Pool,
}

impl SubflowInvocationsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 登记一条父子工作流关联记录。
    pub async fn create_invocation(
        &self,
        params: NewSubflowInvocationParams<'_>,
    ) -> Result<SubflowInvocationRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO subflow_invocations (
                    id, project_id, parent_run_id, parent_node_id, parent_attempt,
                    source_kind, child_workflow_key, child_version_pin, child_run_id,
                    wait_and_resume, on_failure, sandbox_policy, output_mapping, status
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,'running')
                RETURNING *
                "#,
                &[
                    &id,
                    &params.project_id,
                    &params.parent_run_id,
                    &params.parent_node_id,
                    &params.parent_attempt,
                    &params.source_kind,
                    &params.child_workflow_key,
                    &params.child_version_pin,
                    &params.child_run_id,
                    &params.wait_and_resume,
                    &params.on_failure,
                    &params.sandbox_policy,
                    &params.output_mapping,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(map_row(&row))
    }

    /// 按子 Run ID 查询关联记录（供 Worker 在子 Run 终态时反查父 Run）。
    pub async fn get_by_child_run(
        &self,
        child_run_id: Uuid,
    ) -> Result<Option<SubflowInvocationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT * FROM subflow_invocations WHERE child_run_id = $1",
                &[&child_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(map_row))
    }

    /// 统计父 Run 已触发的子工作流调用次数（用于预算守卫）。
    pub async fn count_for_parent_run(&self, parent_run_id: Uuid) -> Result<u32, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::bigint AS cnt FROM subflow_invocations WHERE parent_run_id = $1",
                &[&parent_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let cnt: i64 = row.get("cnt");
        Ok(cnt.max(0) as u32)
    }

    /// 列出父 Run 的全部子工作流调用记录（按创建时间升序）。
    pub async fn list_by_parent_run(
        &self,
        parent_run_id: Uuid,
    ) -> Result<Vec<SubflowInvocationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM subflow_invocations WHERE parent_run_id = $1 ORDER BY created_at ASC",
                &[&parent_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(map_row).collect())
    }

    /// 在子工作流终态时原子更新关联记录，并将处于 `waiting_subflow` 的父 Run 唤醒回 `queued`。
    ///
    /// 注意：不直接把父节点改成终态，而是把子流产出写入 `runs.variables._subflow_results[node_id]`
    /// 并保留 `node_runs.status = 'waiting_subflow'`，让父调度器下次恢复 `reconcile_waiting_interactions`
    /// 时统一完成 `output_mapping` 提升、边路由计算与（动态 Agent 调用时的）引导续跑。
    pub async fn resolve_and_requeue_parent(
        &self,
        inv_id: Uuid,
        final_status: &str,
        result_summary: &Value,
        error_message: Option<&str>,
        guidance: Option<&str>,
        rework_dynamic_agent_node: bool,
    ) -> Result<bool, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let Some(inv_row) = tx
            .query_opt(
                "SELECT * FROM subflow_invocations WHERE id = $1 FOR UPDATE",
                &[&inv_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            return Ok(false);
        };
        let inv = map_row(&inv_row);
        if inv.status != "running" {
            return Ok(false);
        }

        tx.execute(
            r#"
            UPDATE subflow_invocations
            SET status = $2,
                result_summary = $3,
                error_message = $4,
                resolved_at = NOW(),
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&inv.id, &final_status, result_summary, &error_message],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        if !inv.wait_and_resume {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(false);
        }

        let Some(parent_row) = tx
            .query_opt(
                "SELECT status, variables FROM runs WHERE id = $1 FOR UPDATE",
                &[&inv.parent_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(false);
        };
        let parent_status: String = parent_row.get("status");
        if parent_status != "waiting_subflow" {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(false);
        }

        let raw_vars: Value = parent_row.get("variables");
        let mut vars_map: BTreeMap<String, Value> = match raw_vars {
            Value::Object(m) => m.into_iter().collect(),
            Value::Null => BTreeMap::new(),
            _ => {
                return Err(StorageError::Backend(
                    "父 Run variables 不是 JSON 对象，拒绝静默覆盖".to_string(),
                ));
            }
        };
        let slot = vars_map
            .entry("_subflow_results".to_string())
            .or_insert_with(|| json!({}));
        if let Some(map) = slot.as_object_mut() {
            map.insert(inv.parent_node_id.clone(), result_summary.clone());
        }
        if let Some(g) = guidance {
            let g_slot = vars_map
                .entry("_guidance".to_string())
                .or_insert_with(|| json!({}));
            if let Some(gmap) = g_slot.as_object_mut() {
                gmap.insert(inv.parent_node_id.clone(), json!(g));
            }
        }
        let vars_val = Value::Object(vars_map.into_iter().collect());

        if rework_dynamic_agent_node {
            tx.execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = $2 AND status = 'waiting_subflow'
                "#,
                &[&inv.parent_run_id, &inv.parent_node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }

        tx.execute(
            r#"
            UPDATE runs
            SET status = 'queued',
                variables = $2,
                owner_worker_id = NULL,
                lease_until = NULL,
                error = NULL,
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&inv.parent_run_id, &vars_val],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }

    /// 当子工作流失败/取消且策略为 `fallback_approval` 时，将父 Run 平滑转为人工审批。
    pub async fn fallback_subflow_to_approval(
        &self,
        inv_id: Uuid,
        prompt: &str,
        error_message: Option<&str>,
    ) -> Result<bool, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let Some(inv_row) = tx
            .query_opt(
                "SELECT * FROM subflow_invocations WHERE id = $1 FOR UPDATE",
                &[&inv_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            return Ok(false);
        };
        let inv = map_row(&inv_row);
        if inv.status != "running" {
            return Ok(false);
        }

        tx.execute(
            r#"
            UPDATE subflow_invocations
            SET status = 'fallback_approval',
                error_message = $2,
                resolved_at = NOW(),
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&inv.id, &error_message],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        let Some(parent_row) = tx
            .query_opt(
                "SELECT status FROM runs WHERE id = $1 FOR UPDATE",
                &[&inv.parent_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(false);
        };
        let parent_status: String = parent_row.get("status");
        if parent_status != "waiting_subflow" {
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            return Ok(false);
        }

        let app_id = Uuid::new_v4();
        tx.execute(
            r#"
            INSERT INTO approvals (
                id, run_id, project_id, node_id, prompt, assignees,
                interaction_kind, interaction_phase, status
            )
            VALUES ($1, $2, $3, $4, $5, '{}'::jsonb, 'approval', 'during', 'pending')
            "#,
            &[
                &app_id,
                &inv.parent_run_id,
                &inv.project_id,
                &inv.parent_node_id,
                &prompt,
            ],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.execute(
            r#"
            UPDATE node_runs
            SET status = 'waiting_approval', updated_at = NOW()
            WHERE run_id = $1 AND node_id = $2 AND status = 'waiting_subflow'
            "#,
            &[&inv.parent_run_id, &inv.parent_node_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.execute(
            r#"
            UPDATE runs
            SET status = 'waiting_approval',
                owner_worker_id = NULL,
                lease_until = NULL,
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&inv.parent_run_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }
}
