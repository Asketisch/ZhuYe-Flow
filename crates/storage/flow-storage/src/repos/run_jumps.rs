//! Run 原地跳转到前置节点仓储：登记异步跳转信号，或在停态下重置子图并清理下游状态。

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use flow_domain::cleanup_reset_subgraph_variables;
use flow_protocol::{PauseMode, PendingJumpSpec, WorkflowSnapshot, WorkspaceJumpPolicy};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::StorageError;
use crate::repos::runs::{RUN_COLS, RunRow, RunsRepo};

/// 停态/挂起态 Run 原地跳转到前置节点的完整参数。
pub struct ApplyJumpParams<'a> {
    pub run_id: Uuid,
    pub from_node_id: Option<&'a str>,
    pub target_node_id: &'a str,
    pub reset_ids: &'a [String],
    pub reason: &'a str,
    pub feedback: Option<&'a str>,
    pub inputs: &'a BTreeMap<String, Value>,
    pub variables_patch: &'a BTreeMap<String, Value>,
    pub workspace_policy: WorkspaceJumpPolicy,
    pub actor_user_id: Option<Uuid>,
}

impl RunsRepo {
    /// 为运行中或排队中的 Run 登记异步跳转请求，并按策略请求暂停以便调度器安全接管跳转。
    pub async fn set_pending_jump(
        &self,
        run_id: Uuid,
        pending_jump: &PendingJumpSpec,
        pause_mode: PauseMode,
    ) -> Result<RunRow, StorageError> {
        let jump_json =
            serde_json::to_value(pending_jump).map_err(|e| StorageError::Backend(e.to_string()))?;
        let mode_str = pause_mode.as_str();
        let sql = format!(
            r#"
            UPDATE runs
            SET pending_jump = $2,
                pause_requested = TRUE,
                pause_mode = $3,
                updated_at = NOW()
            WHERE id = $1 AND status IN ('queued', 'running')
            RETURNING {RUN_COLS}
            "#
        );
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(&sql, &[&run_id, &jump_json, &mode_str])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| {
                StorageError::Conflict("Run 当前不在运行或排队中，请直接执行停态跳转".to_string())
            })?;
        Ok(RunRow::from_row(&row))
    }

    /// 清除 Run 上已消费的 `pending_jump` 标记。
    pub async fn clear_pending_jump(&self, run_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET pending_jump = NULL, updated_at = NOW() WHERE id = $1",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 在非运行态下原子重置目标前置节点及其下游子图、清理过期变量并重新入队调度。
    pub async fn apply_jump_on_idle_run(
        &self,
        params: ApplyJumpParams<'_>,
    ) -> Result<RunRow, StorageError> {
        let mut client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let cur = tx
            .query_opt(
                "SELECT status, workflow_snapshot, variables FROM runs WHERE id = $1 FOR UPDATE",
                &[&params.run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))?;
        let status: String = cur.get("status");
        if matches!(status.as_str(), "running" | "queued") {
            return Err(StorageError::Conflict(
                "Run 仍在运行或排队中，无法直接执行停态子图重置".to_string(),
            ));
        }

        let snap: WorkflowSnapshot = serde_json::from_value(cur.get("workflow_snapshot"))
            .map_err(|e| StorageError::Backend(format!("工作流快照解析失败: {e}")))?;
        let raw_vars: Value = cur.get("variables");
        let mut vars_map: BTreeMap<String, Value> = raw_vars
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();

        let reset_set: BTreeSet<String> = params.reset_ids.iter().cloned().collect();
        cleanup_reset_subgraph_variables(&mut vars_map, &snap.workflow, &reset_set);

        for (k, v) in params.variables_patch {
            vars_map.insert(k.clone(), v.clone());
        }

        if let Some(fb) = params.feedback.map(str::trim).filter(|s| !s.is_empty()) {
            vars_map.insert("human_guidance".to_string(), json!(fb));
            let g_slot = vars_map
                .entry("_guidance".to_string())
                .or_insert_with(|| json!({}));
            if let Some(gmap) = g_slot.as_object_mut() {
                gmap.insert(params.target_node_id.to_string(), json!(fb));
            }
        }

        let r_slot = vars_map
            .entry("_rework".to_string())
            .or_insert_with(|| json!({}));
        if let Some(rmap) = r_slot.as_object_mut() {
            rmap.insert(
                params.target_node_id.to_string(),
                json!({
                    "from_node": params.from_node_id,
                    "reason": params.reason,
                    "findings": [],
                    "manual": true,
                }),
            );
        }
        vars_map.insert("rework_reason".to_string(), json!(params.reason));

        if !params.inputs.is_empty() {
            let i_slot = vars_map
                .entry("_node_inputs".to_string())
                .or_insert_with(|| json!({}));
            if let Some(imap) = i_slot.as_object_mut() {
                imap.insert(params.target_node_id.to_string(), json!(params.inputs));
            }
        }

        let prev_cnt = vars_map
            .get("_manual_jump_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        vars_map.insert("_manual_jump_count".to_string(), json!(prev_cnt + 1));

        let history_entry = json!({
            "source": "human",
            "from_node": params.from_node_id,
            "target_node": params.target_node_id,
            "reason": params.reason,
            "workspace_policy": params.workspace_policy.as_str(),
            "actor_user_id": params.actor_user_id,
            "at": Utc::now(),
        });
        let h_slot = vars_map
            .entry("_jump_history".to_string())
            .or_insert_with(|| json!([]));
        if let Some(arr) = h_slot.as_array_mut() {
            arr.push(history_entry);
        }

        if params.workspace_policy == WorkspaceJumpPolicy::RollbackGit {
            let sha_row = tx
                .query_opt(
                    r#"
                    SELECT git_head_sha FROM node_runs
                    WHERE run_id = $1 AND node_id = $2 AND is_finally = FALSE AND git_head_sha IS NOT NULL
                    ORDER BY attempt DESC
                    LIMIT 1
                    "#,
                    &[&params.run_id, &params.target_node_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            if let Some(r) = sha_row
                && let Some(sha) = r.get::<_, Option<String>>("git_head_sha")
            {
                vars_map.insert(
                    "_pending_git_rollback".to_string(),
                    json!({
                        "target_node_id": params.target_node_id,
                        "git_head_sha": sha,
                    }),
                );
            }
        }

        if !params.reset_ids.is_empty() {
            tx.execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = ANY($2) AND is_finally = FALSE AND status <> 'reworked'
                "#,
                &[&params.run_id, &params.reset_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "UPDATE artifacts SET is_stale = TRUE WHERE run_id = $1 AND node_id = ANY($2) AND is_stale = FALSE",
                &[&params.run_id, &params.reset_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }

        let mut cancel_nodes: Vec<String> = params.reset_ids.to_vec();
        if let Some(from_id) = params.from_node_id
            && !cancel_nodes.iter().any(|n| n == from_id)
        {
            cancel_nodes.push(from_id.to_string());
        }
        if !cancel_nodes.is_empty() {
            tx.execute(
                r#"
                UPDATE approvals
                SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW()
                WHERE run_id = $1 AND node_id = ANY($2) AND status = 'pending'
                "#,
                &[&params.run_id, &cancel_nodes],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }

        let next_vars = Value::Object(vars_map.into_iter().collect());
        let sql = format!(
            r#"
            UPDATE runs
            SET status = 'queued',
                variables = $2,
                owner_worker_id = NULL,
                lease_until = NULL,
                cancel_requested = FALSE,
                pause_requested = FALSE,
                pending_jump = NULL,
                taken_over_by = NULL,
                error = NULL,
                finished_at = NULL,
                updated_at = NOW()
            WHERE id = $1
            RETURNING {RUN_COLS}
            "#
        );
        let row = tx
            .query_one(&sql, &[&params.run_id, &next_vars])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunRow::from_row(&row))
    }
}
