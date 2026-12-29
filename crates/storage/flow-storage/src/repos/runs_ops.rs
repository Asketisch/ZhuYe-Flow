//! Run 精细控制扩展仓储：Git 上下文、手动放行、单节点重试、指定节点重跑、删除与日志筛选。

use std::collections::{BTreeMap, BTreeSet};

use flow_domain::cleanup_reset_subgraph_variables;
use flow_protocol::{GateDecision, GateResult, WorkflowSnapshot};
use uuid::Uuid;

use crate::StorageError;
use crate::repos::node_runs::RunEventRow;
use crate::repos::runs::{RunRow, RunsRepo};

impl RunsRepo {
    /// 写入 Run 创建或准备阶段解析出的代码仓库与分支上下文。
    pub async fn set_git_context(
        &self,
        run_id: Uuid,
        repository_id: Option<Uuid>,
        base_branch: Option<&str>,
        work_branch: Option<&str>,
        git_commit_sha: Option<&str>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                UPDATE runs
                SET repository_id = COALESCE($2, repository_id),
                    base_branch = COALESCE($3, base_branch),
                    work_branch = COALESCE($4, work_branch),
                    git_commit_sha = COALESCE($5, git_commit_sha),
                    updated_at = NOW()
                WHERE id = $1
                "#,
                &[
                    &run_id,
                    &repository_id,
                    &base_branch,
                    &work_branch,
                    &git_commit_sha,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 绑定 Run 所属需求工作项。
    pub async fn set_issue_id(&self, run_id: Uuid, issue_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET issue_id = $2, updated_at = NOW() WHERE id = $1",
                &[&run_id, &issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 直接取消处于 `queued` / `waiting_approval` / `paused` 的非运行态 Run，并清除挂起审批。
    pub async fn cancel_idle_or_waiting_run(&self, run_id: Uuid) -> Result<bool, StorageError> {
        let mut client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let res = tx
            .execute(
                r#"
                UPDATE runs
                SET status = 'cancelled',
                    cancel_requested = TRUE,
                    pause_requested = FALSE,
                    owner_worker_id = NULL,
                    lease_until = NULL,
                    error = COALESCE(error, '用户手动取消运行'),
                    finished_at = NOW(),
                    updated_at = NOW()
                WHERE id = $1 AND status IN ('queued', 'waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow', 'paused')
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if res > 0 {
            tx.execute(
                "UPDATE approvals SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW() WHERE run_id = $1 AND status = 'pending'",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "UPDATE capability_requests SET status = 'cancelled', updated_at = NOW() WHERE origin_run_id = $1 AND status IN ('requested', 'approved', 'forging')",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "UPDATE node_runs SET status = 'cancelled', finished_at = NOW(), updated_at = NOW() WHERE run_id = $1 AND status IN ('running', 'paused', 'waiting_input', 'waiting_approval', 'waiting_capability', 'waiting_subflow', 'pending')",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(res > 0)
    }

    /// 手动放行已失败的确定性节点并重新入队继续执行下游分支。
    pub async fn pass_failed_node(
        &self,
        run_id: Uuid,
        node_id: &str,
        downstream_reset_ids: &[String],
        reason: &str,
    ) -> Result<(), StorageError> {
        let gate = serde_json::to_value(GateResult {
            decision: GateDecision::Pass,
            reason: reason.to_string(),
            action_required: None,
            summary: Some("人工手动放行失败节点".to_string()),
            jump_to: None,
            findings: vec![],
            route: vec![],
            input_schema: vec![],
        })
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        let mut client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let nr_row = tx
            .query_opt(
                r#"
                SELECT id, status FROM node_runs
                WHERE run_id = $1 AND node_id = $2 AND is_finally = FALSE
                ORDER BY attempt DESC
                LIMIT 1
                FOR UPDATE
                "#,
                &[&run_id, &node_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound(format!("未找到节点 `{node_id}` 的执行记录")))?;
        let nr_id: Uuid = nr_row.get("id");
        let nr_status: String = nr_row.get("status");
        if nr_status != "failed" {
            return Err(StorageError::Conflict(format!(
                "仅 failed 状态的节点可手动放行（当前状态: {nr_status}）"
            )));
        }

        tx.execute(
            r#"
            UPDATE node_runs
            SET status = 'succeeded',
                gate_result = $2,
                route_decision = NULL,
                error = NULL,
                finished_at = COALESCE(finished_at, NOW()),
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&nr_id, &gate],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        if !downstream_reset_ids.is_empty() {
            tx.execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = ANY($2) AND status IN ('skipped', 'cancelled', 'failed')
                "#,
                &[&run_id, &downstream_reset_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }

        let updated = tx
            .execute(
                r#"
                UPDATE runs
                SET status = 'queued',
                    owner_worker_id = NULL,
                    lease_until = NULL,
                    cancel_requested = FALSE,
                    pause_requested = FALSE,
                    error = NULL,
                    finished_at = NULL,
                    updated_at = NOW()
                WHERE id = $1 AND status IN ('failed', 'paused', 'waiting_input', 'cancelled')
                "#,
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if updated == 0 {
            return Err(StorageError::Conflict(
                "仅 failed / paused / cancelled 状态的 Run 可手动放行续跑".to_string(),
            ));
        }

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 重试或从指定节点原地重跑：重置 `reset_ids`（目标节点及全部下游）并保留上游已完成成果。
    pub async fn reset_subgraph_for_rerun(
        &self,
        run_id: Uuid,
        target_node_id: &str,
        reset_ids: &[String],
        feedback: Option<&str>,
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
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))?;
        let status: String = cur.get("status");
        if matches!(status.as_str(), "running" | "queued") {
            return Err(StorageError::Conflict(
                "Run 仍在运行或排队中，请先取消或暂停后再重跑指定节点".to_string(),
            ));
        }

        let snap: WorkflowSnapshot = serde_json::from_value(cur.get("workflow_snapshot"))
            .map_err(|e| StorageError::Backend(format!("快照解析失败: {e}")))?;
        let raw_vars: serde_json::Value = cur.get("variables");
        let mut vars_map: BTreeMap<String, serde_json::Value> = raw_vars
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        let reset_set: BTreeSet<String> = reset_ids.iter().cloned().collect();
        cleanup_reset_subgraph_variables(&mut vars_map, &snap.workflow, &reset_set);

        if let Some(fb) = feedback.map(str::trim).filter(|s| !s.is_empty()) {
            let guidance = vars_map
                .entry("_guidance".to_string())
                .or_insert_with(|| serde_json::json!({}));
            if let Some(gmap) = guidance.as_object_mut() {
                gmap.insert(target_node_id.to_string(), serde_json::json!(fb));
            }
        }
        let vars = serde_json::Value::Object(vars_map.into_iter().collect());

        if !reset_ids.is_empty() {
            tx.execute(
                r#"
                UPDATE node_runs
                SET status = 'reworked', updated_at = NOW()
                WHERE run_id = $1 AND node_id = ANY($2) AND is_finally = FALSE AND status <> 'reworked'
                "#,
                &[&run_id, &reset_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "UPDATE artifacts SET is_stale = TRUE WHERE run_id = $1 AND node_id = ANY($2) AND is_stale = FALSE",
                &[&run_id, &reset_ids],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "UPDATE approvals SET status = 'cancelled', lock_version = lock_version + 1, updated_at = NOW() WHERE run_id = $1 AND node_id = ANY($2) AND status = 'pending'",
                &[&run_id, &reset_ids],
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
                cancel_requested = FALSE,
                pause_requested = FALSE,
                error = NULL,
                finished_at = NULL,
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&run_id, &vars],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        self.get_by_id(run_id)
            .await?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))
    }

    /// 安全删除已终态的 Run（事务行锁保护，进行中的 Run 返回 409）。
    pub async fn delete_terminal_run(&self, run_id: Uuid) -> Result<(), StorageError> {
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
                "SELECT status FROM runs WHERE id = $1 FOR UPDATE",
                &[&run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("Run 不存在".to_string()))?;
        let st: String = row.get("status");
        if !matches!(st.as_str(), "succeeded" | "failed" | "cancelled") {
            return Err(StorageError::Conflict(format!(
                "仅终态 Run 可删除（当前状态: {st}，请先取消）"
            )));
        }
        tx.execute("DELETE FROM runs WHERE id = $1", &[&run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 按节点、事件分类与游标过滤查询 Run 事件流（供事件筛选与日志导出使用）。
    pub async fn list_events_filtered(
        &self,
        run_id: Uuid,
        node_id: Option<&str>,
        category: Option<&str>,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<RunEventRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let capped = limit.clamp(1, 5000);
        let rows = client
            .query(
                r#"
                SELECT seq, run_id, node_id, category, event_type, payload, created_at,
                       attempt, span_id, parent_span_id, stream, truncated, full_output_uri
                FROM run_events
                WHERE run_id = $1
                  AND seq > $2
                  AND ($3::text IS NULL OR node_id = $3)
                  AND ($4::text IS NULL OR category = $4)
                ORDER BY seq ASC
                LIMIT $5
                "#,
                &[&run_id, &after_seq, &node_id, &category, &capped],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RunEventRow::from_row).collect())
    }

    /// 列出某父 Run 关联的子工作流 Run。
    pub async fn list_child_runs(
        &self,
        parent_run_id: Uuid,
    ) -> Result<Vec<super::runs::RunRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {} FROM runs WHERE parent_run_id = $1 ORDER BY created_at ASC",
            super::runs::RUN_COLS
        );
        let rows = client
            .query(&sql, &[&parent_run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(super::runs::RunRow::from_row).collect())
    }

    /// 保存 Run 启动时的沙箱覆写快照。
    pub async fn set_sandbox_overrides(
        &self,
        run_id: Uuid,
        overrides: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE runs SET sandbox_overrides = $2, updated_at = NOW() WHERE id = $1",
                &[&run_id, overrides],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 将澄清卡片的答复写入关联非终态 Run 的 `variables._question_answers[comment_id]`。
    /// 返回 `Ok(true)` 表示目标 Run 处于 `paused` / `waiting_input` 等挂起态，调用方可据此广播唤醒。
    pub async fn record_question_answer_on_run(
        &self,
        project_id: Uuid,
        run_id: Uuid,
        comment_id: Uuid,
        answer_json: &serde_json::Value,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let key = comment_id.to_string();
        let row = client
            .query_opt(
                r#"
                UPDATE runs
                SET variables = jsonb_set(
                    jsonb_set(
                        CASE WHEN jsonb_typeof(variables) = 'object' THEN variables ELSE '{}'::jsonb END,
                        '{_question_answers}',
                        CASE WHEN jsonb_typeof(variables->'_question_answers') = 'object'
                             THEN variables->'_question_answers' ELSE '{}'::jsonb END,
                        true
                    ),
                    ARRAY['_question_answers', $3::text],
                    $4::jsonb,
                    true
                ),
                updated_at = NOW()
                WHERE id = $1
                  AND project_id = $2
                  AND status NOT IN ('succeeded', 'failed', 'cancelled')
                RETURNING status
                "#,
                &[&run_id, &project_id, &key, answer_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.is_some_and(|r| {
            let st: String = r.get(0);
            matches!(st.as_str(), "paused" | "waiting_input" | "waiting_approval")
        }))
    }
}
