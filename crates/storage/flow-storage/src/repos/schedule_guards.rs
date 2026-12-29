//! 定时任务守卫仓储扩展（前置检测脚本、临时截止时间与错误分级退避/自动暂停）。

use chrono::{DateTime, Utc};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;
use crate::repos::schedules_ext::{ScheduleExtRow, SchedulesExtRepo};

/// 定时任务守卫字段批量更新参数。
#[derive(Debug, Clone)]
pub struct ScheduleGuardUpdate {
    pub check_script: Option<Option<String>>,
    pub ends_at: Option<Option<DateTime<Utc>>>,
    pub enabled: Option<bool>,
    pub clear_ended: bool,
    pub clear_failure_streak: bool,
}

impl SchedulesExtRepo {
    /// 获取所有到期且尚未结束的临时定时任务（供 Worker 原子收口）。
    pub async fn list_cutoff_due(&self, limit: i64) -> Result<Vec<ScheduleExtRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM schedules \
                 WHERE ended_at IS NULL AND ends_at IS NOT NULL AND ends_at <= NOW() \
                 ORDER BY ends_at ASC LIMIT $1",
                &[&limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ScheduleExtRow::from_row).collect())
    }

    /// 幂等结束临时定时任务（仅 `ended_at IS NULL` 时写入），并同步暂停后续触发。
    pub async fn mark_schedule_ended(
        &self,
        id: Uuid,
        reason: &str,
    ) -> Result<Option<ScheduleExtRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row: Option<Row> = client
            .query_opt(
                "UPDATE schedules \
                 SET ended_at = NOW(), end_reason = $2, enabled = FALSE, \
                     paused_reason = CASE WHEN $2 = 'cutoff' THEN '已到达截止时间 ends_at，自动结束' ELSE '任务已完成，自动结束' END, \
                     updated_at = NOW() \
                 WHERE id = $1 AND ended_at IS NULL \
                 RETURNING *",
                &[&id, &reason],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ScheduleExtRow::from_row))
    }

    /// 更新定时任务守卫配置（前置检测脚本、截止时间、启停与人工恢复）。
    pub async fn update_guard_config(
        &self,
        id: Uuid,
        patch: &ScheduleGuardUpdate,
    ) -> Result<ScheduleExtRow, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let current = self
            .get_extended_schedule(id)
            .await?
            .ok_or_else(|| StorageError::NotFound("定时任务不存在".to_string()))?;
        let next_check_script = match &patch.check_script {
            Some(v) => v.clone(),
            None => current.check_script.clone(),
        };
        let next_ends_at = match &patch.ends_at {
            Some(v) => *v,
            None => current.ends_at,
        };
        let next_enabled = patch.enabled.unwrap_or(current.enabled);
        let (next_ended_at, next_end_reason) = if patch.clear_ended {
            (None, None)
        } else {
            (current.ended_at, current.end_reason.clone())
        };
        let (next_streak, next_kind, next_backoff, next_paused_reason) =
            if patch.clear_failure_streak {
                (0, None, None, None)
            } else {
                (
                    current.failure_streak,
                    current.last_failure_kind.clone(),
                    current.backoff_until,
                    current.paused_reason.clone(),
                )
            };
        let row = client
            .query_one(
                "UPDATE schedules \
                 SET check_script = $2, ends_at = $3, enabled = $4, \
                     ended_at = $5, end_reason = $6, \
                     failure_streak = $7, last_failure_kind = $8, \
                     backoff_until = $9, paused_reason = $10, updated_at = NOW() \
                 WHERE id = $1 RETURNING *",
                &[
                    &id,
                    &next_check_script,
                    &next_ends_at,
                    &next_enabled,
                    &next_ended_at,
                    &next_end_reason,
                    &next_streak,
                    &next_kind,
                    &next_backoff,
                    &next_paused_reason,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ScheduleExtRow::from_row(&row))
    }

    /// 记录一次定时失败后的退避/暂停状态。
    pub async fn apply_failure_streak(
        &self,
        id: Uuid,
        next_streak: i32,
        failure_kind: &str,
        backoff_until: Option<DateTime<Utc>>,
        should_pause: bool,
        paused_reason: Option<&str>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE schedules \
                 SET failure_streak = $2, last_failure_kind = $3, backoff_until = $4, \
                     enabled = CASE WHEN $5 THEN FALSE ELSE enabled END, \
                     paused_reason = CASE WHEN $5 THEN $6 ELSE paused_reason END, \
                     updated_at = NOW() \
                 WHERE id = $1",
                &[
                    &id,
                    &next_streak,
                    &failure_kind,
                    &backoff_until,
                    &should_pause,
                    &paused_reason,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 清零失败连击状态（用于成功运行、凭据修复或手动恢复后）。
    pub async fn reset_failure_streak(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE schedules \
                 SET failure_streak = 0, last_failure_kind = NULL, \
                     backoff_until = NULL, paused_reason = NULL, updated_at = NOW() \
                 WHERE id = $1 AND (failure_streak > 0 OR backoff_until IS NOT NULL OR paused_reason IS NOT NULL)",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 按关联项目查询最早一次本轮连击失败时间（用于判断是否跨越暂停时间窗）。
    pub async fn earliest_recent_failure_at(
        &self,
        schedule_id: Uuid,
        streak: i32,
    ) -> Result<Option<DateTime<Utc>>, StorageError> {
        if streak <= 0 {
            return Ok(None);
        }
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT MIN(started_at) AS first_at FROM ( \
                     SELECT started_at FROM schedule_job_executions \
                     WHERE schedule_id = $1 AND status = 'failed' \
                     ORDER BY started_at DESC LIMIT $2 \
                 ) sub",
                &[&schedule_id, &(streak.max(1) as i64)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.and_then(|r| r.get::<_, Option<DateTime<Utc>>>("first_at")))
    }

    /// 若定时任务已结束，取消尚未开始执行的排队 Run（零 LLM 消耗）。
    pub async fn cancel_queued_runs_for_workflow(
        &self,
        workflow_id: Uuid,
        project_id: Uuid,
    ) -> Result<u64, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let count = client
            .execute(
                "UPDATE runs SET status = 'cancelled', error_message = '关联临时定时任务已到达截止时间', \
                 finished_at = NOW(), updated_at = NOW() \
                 WHERE workflow_id = $1 AND project_id = $2 AND status = 'queued' \
                 AND COALESCE(variables->>'_unattended', 'false') = 'true'",
                &[&workflow_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(count)
    }
}
