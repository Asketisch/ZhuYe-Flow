//! Run 交互控制扩展仓储：暂停策略、接管、动态断点与带补丁恢复。

use std::collections::BTreeMap;

use flow_protocol::{PauseMode, RuntimeBreakpoints};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::StorageError;
use crate::repos::runs::{RUN_COLS, RunRow, RunsRepo};

/// Run 控制面中断标记快照（供 Worker 心跳及时响应立即暂停与取消）。
#[derive(Debug, Clone)]
pub struct RunControlFlags {
    pub pause_requested: bool,
    pub pause_mode: String,
    pub cancel_requested: bool,
    pub has_pending_jump: bool,
}

impl RunsRepo {
    /// 轻量读取 Run 控制标志位（用于 Worker 心跳秒级感知立即暂停或异步跳转请求）。
    pub async fn get_control_flags(
        &self,
        run_id: Uuid,
    ) -> Result<Option<RunControlFlags>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT pause_requested, pause_mode, cancel_requested, (pending_jump IS NOT NULL) AS has_pending_jump FROM runs WHERE id = $1",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| RunControlFlags {
            pause_requested: r.get("pause_requested"),
            pause_mode: r.get("pause_mode"),
            cancel_requested: r.get("cancel_requested"),
            has_pending_jump: r.get("has_pending_jump"),
        }))
    }

    /// 请求暂停或恢复 Run（支持优雅暂停 `after_current` 与立即中断 `immediate`）。
    ///
    /// 注意：当 Run 正在 `running` 时只设置 `pause_requested` 与 `pause_mode`，绝不直接覆盖 `status`，
    /// 避免破坏 Worker 租约围栏导致节点产出丢失。
    pub async fn request_pause_with_mode(
        &self,
        run_id: Uuid,
        pause: bool,
        mode: PauseMode,
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let mode_str = mode.as_str();
        if pause {
            client
                .execute(
                    r#"
                    UPDATE runs
                    SET pause_requested = TRUE,
                        pause_mode = $2,
                        status = CASE WHEN status = 'queued' THEN 'paused' ELSE status END,
                        updated_at = NOW()
                    WHERE id = $1 AND status IN ('queued', 'running', 'paused')
                    "#,
                    &[&run_id, &mode_str],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
        } else {
            let mut client = client;
            let tx = client
                .transaction()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                r#"
                UPDATE approvals
                SET status = 'continued',
                    decision = 'continue',
                    decided_at = NOW(),
                    lock_version = lock_version + 1,
                    updated_at = NOW()
                WHERE run_id = $1 AND status = 'pending' AND interaction_kind = 'breakpoint'
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                r#"
                UPDATE runs
                SET pause_requested = FALSE,
                    taken_over_by = NULL,
                    status = CASE WHEN status = 'paused' THEN 'queued' ELSE status END,
                    owner_worker_id = CASE WHEN status = 'paused' THEN NULL ELSE owner_worker_id END,
                    lease_until = CASE WHEN status = 'paused' THEN NULL ELSE lease_until END,
                    updated_at = NOW()
                WHERE id = $1
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.commit()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
        }
        Ok(())
    }

    /// 接管暂停或移交恢复（持久化记录 `taken_over_by`）。
    pub async fn set_takeover(
        &self,
        run_id: Uuid,
        user_id: Option<Uuid>,
        mode: PauseMode,
    ) -> Result<(), StorageError> {
        if let Some(uid) = user_id {
            let client = self
                .pool()
                .get()
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            let mode_str = mode.as_str();
            client
                .execute(
                    r#"
                    UPDATE runs
                    SET taken_over_by = $2,
                        pause_requested = TRUE,
                        pause_mode = $3,
                        status = CASE WHEN status = 'queued' THEN 'paused' ELSE status END,
                        updated_at = NOW()
                    WHERE id = $1 AND status IN ('queued', 'running', 'paused', 'waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow')
                    "#,
                    &[&run_id, &uid, &mode_str],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
        } else {
            self.request_pause_with_mode(run_id, false, mode).await?;
        }
        Ok(())
    }

    /// 更新 Run 运行期动态断点集合（允许对正在执行的 Run 随时增删节点前后断点）。
    pub async fn update_runtime_breakpoints(
        &self,
        run_id: Uuid,
        breakpoints: &RuntimeBreakpoints,
    ) -> Result<RunRow, StorageError> {
        let bp_json =
            serde_json::to_value(breakpoints).map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE runs SET runtime_breakpoints = $2, updated_at = NOW() WHERE id = $1 RETURNING {RUN_COLS}"
        );
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(&sql, &[&run_id, &bp_json])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))?;
        Ok(RunRow::from_row(&row))
    }

    /// 带可选变量补丁与引导意见恢复暂停中的 Run，并自动放行挂起的断点交互记录。
    pub async fn resume_with_patch(
        &self,
        run_id: Uuid,
        variables_patch: Option<&BTreeMap<String, Value>>,
        feedback: Option<&str>,
        node_id: Option<&str>,
        actor_user_id: Option<Uuid>,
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
                "SELECT status, variables FROM runs WHERE id = $1 FOR UPDATE",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))?;
        let cur_status: String = cur.get("status");
        if matches!(cur_status.as_str(), "succeeded" | "failed" | "cancelled") {
            return Err(StorageError::Conflict(format!(
                "终态 Run（{cur_status}）无法直接恢复，请使用重跑或跳转前置节点"
            )));
        }

        let mut vars: Value = cur.get("variables");
        if let Some(obj) = vars.as_object_mut() {
            if let Some(patch) = variables_patch {
                for (k, v) in patch {
                    obj.insert(k.clone(), v.clone());
                }
            }
            if let Some(fb) = feedback.map(str::trim).filter(|s| !s.is_empty()) {
                obj.insert("human_guidance".to_string(), json!(fb));
                if let Some(nid) = node_id {
                    let slot = obj
                        .entry("_guidance".to_string())
                        .or_insert_with(|| json!({}));
                    if let Some(gmap) = slot.as_object_mut() {
                        gmap.insert(nid.to_string(), json!(fb));
                    }
                }
            }
        }

        tx.execute(
            r#"
            UPDATE approvals
            SET status = 'continued',
                decision = 'continue',
                feedback = COALESCE($2, feedback),
                decided_by = COALESCE($3, decided_by),
                decided_at = NOW(),
                lock_version = lock_version + 1,
                updated_at = NOW()
            WHERE run_id = $1
              AND status = 'pending'
              AND interaction_kind = 'breakpoint'
              AND ($4::text IS NULL OR node_id = $4)
            "#,
            &[&run_id, &feedback, &actor_user_id, &node_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        let sql = format!(
            r#"
            UPDATE runs
            SET pause_requested = FALSE,
                taken_over_by = NULL,
                variables = $2,
                status = CASE WHEN status = 'paused' THEN 'queued' ELSE status END,
                owner_worker_id = CASE WHEN status = 'paused' THEN NULL ELSE owner_worker_id END,
                lease_until = CASE WHEN status = 'paused' THEN NULL ELSE lease_until END,
                updated_at = NOW()
            WHERE id = $1
            RETURNING {RUN_COLS}
            "#
        );
        let updated = tx
            .query_one(&sql, &[&run_id, &vars])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunRow::from_row(&updated))
    }

    /// 原子创建完整 Run（含 Git 上下文、需求绑定与沙箱覆写），杜绝 Worker 抢跑读到半初始化行。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_run_complete(
        &self,
        project_id: Option<Uuid>,
        workflow_id: Uuid,
        workflow_revision: i32,
        parent_run_id: Option<Uuid>,
        triggered_by: Option<Uuid>,
        snapshot: serde_json::Value,
        inputs: serde_json::Value,
        variables: serde_json::Value,
        repository_id: Option<Uuid>,
        base_branch: Option<&str>,
        work_branch: Option<&str>,
        issue_id: Option<Uuid>,
        sandbox_overrides: Option<&serde_json::Value>,
    ) -> Result<RunRow, StorageError> {
        let id = Uuid::new_v4();
        let sql = format!(
            "INSERT INTO runs (id, project_id, workflow_id, workflow_revision, parent_run_id, triggered_by, status, workflow_snapshot, inputs, variables, repository_id, base_branch, work_branch, issue_id, sandbox_overrides) \
             VALUES ($1,$2,$3,$4,$5,$6,'queued',$7,$8,$9,$10,$11,$12,$13,$14) RETURNING {RUN_COLS}"
        );
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                &sql,
                &[
                    &id,
                    &project_id,
                    &workflow_id,
                    &workflow_revision,
                    &parent_run_id,
                    &triggered_by,
                    &snapshot,
                    &inputs,
                    &variables,
                    &repository_id,
                    &base_branch,
                    &work_branch,
                    &issue_id,
                    &sandbox_overrides,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RunRow::from_row(&row))
    }

    /// 带 generation 围栏更新运行期变量与累计用量，防止租约失效的旧 Worker 覆盖新进度。
    pub async fn update_runtime_vars_fenced(
        &self,
        run_id: Uuid,
        worker_id: &str,
        generation: i32,
        variables: &serde_json::Value,
        usage_totals: &serde_json::Value,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE runs SET variables = $4, usage_totals = $5, updated_at = NOW() \
                 WHERE id = $1 AND owner_worker_id = $2 AND execution_generation = $3",
                &[&run_id, &worker_id, &generation, variables, usage_totals],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
