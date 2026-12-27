//! 动态能力扩展需求（`capability_requests`）与等待能力原 Run 原子热加载唤醒仓储。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{ToolHubSpec, WorkflowSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// `capability_requests` 数据库行映射。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityRequestRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub origin_run_id: Option<Uuid>,
    pub origin_node_id: Option<String>,
    pub origin_attempt: Option<i32>,
    pub mode: String,
    pub status: String,
    pub title: String,
    pub desired_tool_key: Option<String>,
    pub request_payload: Value,
    pub forge_run_id: Option<Uuid>,
    pub resolved_tool_key: Option<String>,
    pub resolved_tool_version: Option<String>,
    pub resolution_note: Option<String>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CapabilityRequestRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            origin_run_id: r.get("origin_run_id"),
            origin_node_id: r.get("origin_node_id"),
            origin_attempt: r.get("origin_attempt"),
            mode: r.get("mode"),
            status: r.get("status"),
            title: r.get("title"),
            desired_tool_key: r.get("desired_tool_key"),
            request_payload: r.get("request_payload"),
            forge_run_id: r.get("forge_run_id"),
            resolved_tool_key: r.get("resolved_tool_key"),
            resolved_tool_version: r.get("resolved_tool_version"),
            resolution_note: r.get("resolution_note"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 创建动态能力扩展需求的参数。
pub struct NewCapabilityRequestParams<'a> {
    pub project_id: Option<Uuid>,
    pub origin_run_id: Option<Uuid>,
    pub origin_node_id: Option<&'a str>,
    pub origin_attempt: Option<i32>,
    pub mode: &'a str,
    pub title: &'a str,
    pub desired_tool_key: Option<&'a str>,
    pub request_payload: Value,
    pub created_by: Option<Uuid>,
}

const CAP_COLS: &str = "id, project_id, origin_run_id, origin_node_id, origin_attempt, mode, status, title, desired_tool_key, request_payload, forge_run_id, resolved_tool_key, resolved_tool_version, resolution_note, created_by, created_at, updated_at";

/// 动态能力扩展需求仓储。
#[derive(Clone)]
pub struct CapabilityRequestsRepo {
    pool: Pool,
}

impl CapabilityRequestsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create(
        &self,
        params: NewCapabilityRequestParams<'_>,
    ) -> Result<CapabilityRequestRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "INSERT INTO capability_requests (id, project_id, origin_run_id, origin_node_id, origin_attempt, mode, status, title, desired_tool_key, request_payload, created_by) VALUES ($1,$2,$3,$4,$5,$6,'pending',$7,$8,$9,$10) RETURNING {CAP_COLS}"
        );
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &params.project_id,
                    &params.origin_run_id,
                    &params.origin_node_id,
                    &params.origin_attempt,
                    &params.mode,
                    &params.title,
                    &params.desired_tool_key,
                    &params.request_payload,
                    &params.created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(CapabilityRequestRow::from_row(&row))
    }

    pub async fn attach_forge_run(
        &self,
        req_id: Uuid,
        forge_run_id: Uuid,
    ) -> Result<CapabilityRequestRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE capability_requests
            SET forge_run_id = $2, status = 'forging', updated_at = NOW()
            WHERE id = $1
            RETURNING {CAP_COLS}
            "#
        );
        let row = client
            .query_opt(&sql, &[&req_id, &forge_run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("能力扩展需求不存在".to_string()))?;
        Ok(CapabilityRequestRow::from_row(&row))
    }

    pub async fn mark_resolved(
        &self,
        req_id: Uuid,
        status: &str,
        resolved_tool_key: Option<&str>,
        resolved_tool_version: Option<&str>,
        resolution_note: Option<&str>,
    ) -> Result<CapabilityRequestRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE capability_requests
            SET status = $2,
                resolved_tool_key = COALESCE($3, resolved_tool_key),
                resolved_tool_version = COALESCE($4, resolved_tool_version),
                resolution_note = COALESCE($5, resolution_note),
                updated_at = NOW()
            WHERE id = $1
            RETURNING {CAP_COLS}
            "#
        );
        let row = client
            .query_opt(
                &sql,
                &[
                    &req_id,
                    &status,
                    &resolved_tool_key,
                    &resolved_tool_version,
                    &resolution_note,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("能力扩展需求不存在".to_string()))?;
        Ok(CapabilityRequestRow::from_row(&row))
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<CapabilityRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {CAP_COLS} FROM capability_requests WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(CapabilityRequestRow::from_row))
    }

    pub async fn get_by_forge_run(
        &self,
        forge_run_id: Uuid,
    ) -> Result<Option<CapabilityRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {CAP_COLS} FROM capability_requests WHERE forge_run_id = $1 ORDER BY created_at DESC LIMIT 1"
        );
        let row = client
            .query_opt(&sql, &[&forge_run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(CapabilityRequestRow::from_row))
    }

    pub async fn list_for_project(
        &self,
        project_id: Option<Uuid>,
        status: Option<&str>,
    ) -> Result<Vec<CapabilityRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let st = status.map(str::trim).filter(|s| !s.is_empty());
        let sql = format!(
            r#"
            SELECT {CAP_COLS}
            FROM capability_requests
            WHERE ($1::uuid IS NULL OR project_id = $1)
              AND ($2::text IS NULL OR status = $2)
            ORDER BY created_at DESC
            LIMIT 200
            "#
        );
        let rows = client
            .query(&sql, &[&project_id, &st])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(CapabilityRequestRow::from_row).collect())
    }

    pub async fn list_for_origin_run(
        &self,
        origin_run_id: Uuid,
    ) -> Result<Vec<CapabilityRequestRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {CAP_COLS} FROM capability_requests WHERE origin_run_id = $1 ORDER BY created_at ASC"
        );
        let rows = client
            .query(&sql, &[&origin_run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(CapabilityRequestRow::from_row).collect())
    }

    pub async fn count_for_origin_run(&self, origin_run_id: Uuid) -> Result<u32, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                "SELECT COUNT(*)::bigint AS cnt FROM capability_requests WHERE origin_run_id = $1",
                &[&origin_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let cnt: i64 = row.get("cnt");
        Ok(cnt.max(0) as u32)
    }

    /// 原子热加载新工具并唤醒处于 `waiting_capability` 的原工作流 Run。
    ///
    /// 事务内完成四件事：
    /// 1. 将新发布的 `ToolHubSpec` 合并进原 Run 的 `workflow_snapshot.toolhub_tools`；
    /// 2. 将工具 key 写入 `variables._dynamic_tools[node_id]`，并写入 `_guidance[node_id]`；
    /// 3. 将原节点 `waiting_capability` 行重置为 `reworked`（不增加 `rework_count`），使调度器下次水合即就绪重跑；
    /// 4. 将原 Run 状态切回 `queued` 并清除租约以便 Worker 立即认领。
    pub async fn resume_waiting_capability_run(
        &self,
        origin_run_id: Uuid,
        origin_node_id: &str,
        tool_spec: &ToolHubSpec,
        guidance: &str,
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

        let Some(cur) = tx
            .query_opt(
                "SELECT status, workflow_snapshot, variables FROM runs WHERE id = $1 FOR UPDATE",
                &[&origin_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            return Ok(false);
        };
        let status: String = cur.get("status");
        if status != "waiting_capability" {
            return Ok(false);
        }

        let mut snap: WorkflowSnapshot = serde_json::from_value(cur.get("workflow_snapshot"))
            .map_err(|e| StorageError::Backend(format!("原 Run 快照解析失败: {e}")))?;
        snap.toolhub_tools
            .insert(tool_spec.key.clone(), tool_spec.clone());
        let snap_val =
            serde_json::to_value(&snap).map_err(|e| StorageError::Backend(e.to_string()))?;

        let raw_vars: Value = cur.get("variables");
        let mut vars_map: BTreeMap<String, Value> = match raw_vars {
            Value::Object(m) => m.into_iter().collect(),
            Value::Null => BTreeMap::new(),
            _ => {
                return Err(StorageError::Backend(
                    "原 Run variables 字段不是 JSON 对象，拒绝静默清空".to_string(),
                ));
            }
        };

        let dyn_slot = vars_map
            .entry("_dynamic_tools".to_string())
            .or_insert_with(|| json!({}));
        if let Some(dmap) = dyn_slot.as_object_mut() {
            let arr = dmap
                .entry(origin_node_id.to_string())
                .or_insert_with(|| json!([]));
            if let Some(list) = arr.as_array_mut()
                && !list
                    .iter()
                    .any(|v| v.as_str() == Some(tool_spec.key.as_str()))
            {
                list.push(json!(tool_spec.key));
            }
        }
        let g_slot = vars_map
            .entry("_guidance".to_string())
            .or_insert_with(|| json!({}));
        if let Some(gmap) = g_slot.as_object_mut() {
            gmap.insert(origin_node_id.to_string(), json!(guidance));
        }
        let vars_val = Value::Object(vars_map.into_iter().collect());

        let node_updated = tx
            .execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = $2 AND status = 'waiting_capability'
                "#,
                &[&origin_run_id, &origin_node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if node_updated == 0 {
            return Ok(false);
        }

        tx.execute(
            r#"
            UPDATE runs
            SET status = 'queued',
                workflow_snapshot = $2,
                variables = $3,
                owner_worker_id = NULL,
                lease_until = NULL,
                error = NULL,
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&origin_run_id, &snap_val, &vars_val],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }

    /// 当独立造工具流失败/被驳回/取消时，将等待中的原 Run 平滑转为人工审批介入，防止永久挂起。
    pub async fn fallback_waiting_capability_to_approval(
        &self,
        origin_run_id: Uuid,
        project_id: Option<Uuid>,
        origin_node_id: &str,
        attempt: i32,
        prompt: &str,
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

        let Some(cur) = tx
            .query_opt(
                "SELECT status, project_id FROM runs WHERE id = $1 FOR UPDATE",
                &[&origin_run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
        else {
            return Ok(false);
        };
        let status: String = cur.get("status");
        let run_project_id: Option<Uuid> = cur.get("project_id");
        if status != "waiting_capability" {
            return Ok(false);
        }
        if project_id != run_project_id {
            return Err(StorageError::InvalidInput(
                "能力需求回退审批的项目归属与原 Run 不一致".to_string(),
            ));
        }

        let node_updated = tx
            .execute(
                r#"
                UPDATE node_runs
                SET status = 'waiting_approval', interaction_phase = 'during', updated_at = NOW()
                WHERE run_id = $1 AND node_id = $2 AND status = 'waiting_capability'
                "#,
                &[&origin_run_id, &origin_node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if node_updated == 0 {
            return Ok(false);
        }

        let approval_id = Uuid::new_v4();
        let assignees = json!({ "roles": [], "users": [] });
        let empty_schema = json!([]);
        tx.execute(
            r#"
            INSERT INTO approvals (
                id, run_id, project_id, node_id, status, interaction_kind, interaction_phase,
                prompt, assignees, input_schema, node_attempt
            ) VALUES ($1,$2,$3,$4,'pending','approval','during',$5,$6,$7,$8)
            "#,
            &[
                &approval_id,
                &origin_run_id,
                &run_project_id,
                &origin_node_id,
                &prompt,
                &assignees,
                &empty_schema,
                &attempt.max(1),
            ],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.execute(
            "UPDATE runs SET status = 'waiting_approval', updated_at = NOW() WHERE id = $1",
            &[&origin_run_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }
}
