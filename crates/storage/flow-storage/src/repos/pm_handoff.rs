//! 多态责任人、项目状态目录、看板交接规则与需求自唤醒仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

/// 看板列到工作流/角色的自动交接规则行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueHandoffRuleRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub from_status: String,
    pub to_status: String,
    pub target_workflow_id: Option<Uuid>,
    pub handler_role_id: Option<Uuid>,
    pub auto_dispatch_confirm: bool,
    pub next_status: Option<String>,
    pub back_status: Option<String>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 需求自唤醒调度行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueWakeupRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub issue_id: Uuid,
    pub kind: String,
    pub schedule_expr: Option<String>,
    pub next_fire_at: Option<DateTime<Utc>>,
    pub target_role_id: Option<Uuid>,
    pub payload_json: Value,
    pub revision: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 看板交接与多态指派持久化入口。
#[derive(Clone)]
pub struct PmHandoffRepo {
    pool: Pool,
}

impl PmHandoffRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 更新需求的多态责任人与回传人。
    pub async fn assign_actor(
        &self,
        issue_id: Uuid,
        assignee_type: &str,
        assignee_ref_id: Option<Uuid>,
        return_to_user_id: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let user_fk = if assignee_type == "user" {
            assignee_ref_id
        } else {
            None
        };
        let affected = client
            .execute(
                r#"
                UPDATE issues
                SET assignee_type = $2,
                    assignee_ref_id = $3,
                    assignee_id = $4,
                    return_to_user_id = COALESCE($5, return_to_user_id),
                    updated_at = NOW()
                WHERE id = $1
                "#,
                &[
                    &issue_id,
                    &assignee_type,
                    &assignee_ref_id,
                    &user_fk,
                    &return_to_user_id,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if affected == 0 {
            return Err(StorageError::NotFound(format!("issue {issue_id} 不存在")));
        }
        Ok(())
    }

    /// 读取项目的全部交接规则。
    pub async fn list_rules(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<IssueHandoffRuleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, from_status, to_status, target_workflow_id,
                       handler_role_id, auto_dispatch_confirm, next_status, back_status,
                       enabled, created_at, updated_at
                FROM issue_handoff_rules
                WHERE project_id = $1
                ORDER BY from_status ASC, to_status ASC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(rule_from_row).collect())
    }

    /// 新增或覆盖一条看板列交接规则。
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_rule(
        &self,
        project_id: Uuid,
        from_status: &str,
        to_status: &str,
        target_workflow_id: Option<Uuid>,
        handler_role_id: Option<Uuid>,
        auto_dispatch_confirm: bool,
        next_status: Option<&str>,
        back_status: Option<&str>,
        enabled: bool,
    ) -> Result<IssueHandoffRuleRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO issue_handoff_rules (
                    id, project_id, from_status, to_status, target_workflow_id,
                    handler_role_id, auto_dispatch_confirm, next_status, back_status, enabled
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                ON CONFLICT (project_id, from_status, to_status) DO UPDATE SET
                    target_workflow_id = EXCLUDED.target_workflow_id,
                    handler_role_id = EXCLUDED.handler_role_id,
                    auto_dispatch_confirm = EXCLUDED.auto_dispatch_confirm,
                    next_status = EXCLUDED.next_status,
                    back_status = EXCLUDED.back_status,
                    enabled = EXCLUDED.enabled,
                    updated_at = NOW()
                RETURNING id, project_id, from_status, to_status, target_workflow_id,
                          handler_role_id, auto_dispatch_confirm, next_status, back_status,
                          enabled, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &from_status,
                    &to_status,
                    &target_workflow_id,
                    &handler_role_id,
                    &auto_dispatch_confirm,
                    &next_status,
                    &back_status,
                    &enabled,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rule_from_row(row))
    }

    /// 删除指定项目下的交接规则（强制校验 `project_id` 防止跨租户删除）。
    pub async fn delete_rule(&self, project_id: Uuid, rule_id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM issue_handoff_rules WHERE id = $1 AND project_id = $2",
                &[&rule_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    /// 列出某条需求关联的自唤醒计划。
    pub async fn list_wakeups(&self, issue_id: Uuid) -> Result<Vec<IssueWakeupRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, issue_id, kind, schedule_expr, next_fire_at,
                       target_role_id, payload_json, revision, status, created_at, updated_at
                FROM issue_wakeups
                WHERE issue_id = $1
                ORDER BY created_at DESC
                "#,
                &[&issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(wakeup_from_row).collect())
    }

    /// 创建一条需求自唤醒计划。
    #[allow(clippy::too_many_arguments)]
    pub async fn create_wakeup(
        &self,
        project_id: Uuid,
        issue_id: Uuid,
        kind: &str,
        schedule_expr: Option<&str>,
        next_fire_at: Option<DateTime<Utc>>,
        target_role_id: Option<Uuid>,
        payload_json: &Value,
    ) -> Result<IssueWakeupRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO issue_wakeups (
                    id, project_id, issue_id, kind, schedule_expr,
                    next_fire_at, target_role_id, payload_json
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                RETURNING id, project_id, issue_id, kind, schedule_expr, next_fire_at,
                          target_role_id, payload_json, revision, status, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &issue_id,
                    &kind,
                    &schedule_expr,
                    &next_fire_at,
                    &target_role_id,
                    payload_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(wakeup_from_row(row))
    }

    /// 列出按项目过滤的活跃代理指派需求（供看板筛选「我名下 Agent」）。
    pub async fn list_actor_summary(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<(Uuid, String, Option<Uuid>, Option<Uuid>)>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, assignee_type, assignee_ref_id, return_to_user_id
                FROM issues
                WHERE project_id = $1 AND status <> 'triage'
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect())
    }
}

fn rule_from_row(r: tokio_postgres::Row) -> IssueHandoffRuleRow {
    IssueHandoffRuleRow {
        id: r.get(0),
        project_id: r.get(1),
        from_status: r.get(2),
        to_status: r.get(3),
        target_workflow_id: r.get(4),
        handler_role_id: r.get(5),
        auto_dispatch_confirm: r.get(6),
        next_status: r.get(7),
        back_status: r.get(8),
        enabled: r.get(9),
        created_at: r.get(10),
        updated_at: r.get(11),
    }
}

fn wakeup_from_row(r: tokio_postgres::Row) -> IssueWakeupRow {
    IssueWakeupRow {
        id: r.get(0),
        project_id: r.get(1),
        issue_id: r.get(2),
        kind: r.get(3),
        schedule_expr: r.get(4),
        next_fire_at: r.get(5),
        target_role_id: r.get(6),
        payload_json: r.get(7),
        revision: r.get(8),
        status: r.get(9),
        created_at: r.get(10),
        updated_at: r.get(11),
    }
}
