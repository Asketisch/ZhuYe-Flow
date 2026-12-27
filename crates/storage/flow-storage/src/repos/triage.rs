//! 分诊隔离队列仓储（`issue_triage_items` 与 `issues` 同表隔离）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{TriageItemSummary, TriageSuggestion};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 分诊项查询结果构造参数。
pub struct NewTriageIssueParams<'a> {
    pub project_id: Uuid,
    pub title: &'a str,
    pub description: &'a str,
    pub priority: &'a str,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<&'a str>,
    pub source: &'a str,
    pub external_ref: Option<&'a str>,
    pub suggestions: &'a TriageSuggestion,
    pub created_by: Option<Uuid>,
}

/// 分诊队列处置参数。
pub struct DecideTriageParams<'a> {
    pub issue_id: Uuid,
    pub next_triage_status: &'a str,
    pub target_issue_status: Option<&'a str>,
    pub duplicate_of_issue_id: Option<Uuid>,
    pub snoozed_until: Option<DateTime<Utc>>,
    pub apply_workflow_id: Option<Uuid>,
    pub apply_priority: Option<&'a str>,
    pub decided_by: Uuid,
}

const TRIAGE_SELECT: &str = r#"
    SELECT
        t.issue_id, t.project_id, i.seq_num, i.title, i.description, i.priority,
        i.status AS issue_status, i.workflow_id, i.repository_id, i.base_branch,
        t.triage_status, t.source, t.external_ref, t.duplicate_of_issue_id,
        t.snoozed_until, t.suggestions_json, t.decided_by, t.decided_at,
        t.created_at, t.updated_at
    FROM issue_triage_items t
    INNER JOIN issues i ON i.id = t.issue_id
"#;

fn row_to_summary(r: &Row) -> TriageItemSummary {
    let raw_sug: Value = r.get("suggestions_json");
    let suggestions: TriageSuggestion = serde_json::from_value(raw_sug).unwrap_or_default();
    TriageItemSummary {
        issue_id: r.get("issue_id"),
        project_id: r.get("project_id"),
        seq_num: r.get("seq_num"),
        title: r.get("title"),
        description: r.get("description"),
        priority: r.get("priority"),
        issue_status: r.get("issue_status"),
        workflow_id: r.get("workflow_id"),
        repository_id: r.get("repository_id"),
        base_branch: r.get("base_branch"),
        triage_status: r.get("triage_status"),
        source: r.get("source"),
        external_ref: r.get("external_ref"),
        duplicate_of_issue_id: r.get("duplicate_of_issue_id"),
        snoozed_until: r.get("snoozed_until"),
        suggestions,
        decided_by: r.get("decided_by"),
        decided_at: r.get("decided_at"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

/// 分诊隔离队列仓储。
#[derive(Clone)]
pub struct TriageRepo {
    pool: Pool,
}

impl TriageRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 原子创建 `status = 'triage'` 的底层工作项与分诊元数据记录。
    pub async fn create_item(
        &self,
        params: NewTriageIssueParams<'_>,
    ) -> Result<TriageItemSummary, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        // 与 IssuesRepo::create 复用相同的项目级事务咨询锁，防止并发 seq_num 撞号。
        let lock_key = format!("issue_seq:{}", params.project_id);
        tx.execute("SELECT pg_advisory_xact_lock(hashtext($1))", &[&lock_key])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let seq_num: i32 = tx
            .query_one(
                "SELECT COALESCE(MAX(seq_num), 0) + 1 AS next_seq FROM issues WHERE project_id = $1",
                &[&params.project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get("next_seq");

        let issue_id = Uuid::new_v4();
        tx.execute(
            r#"
            INSERT INTO issues (
                id, project_id, seq_num, title, description, status, priority,
                workflow_id, repository_id, base_branch, created_by
            ) VALUES ($1, $2, $3, $4, $5, 'triage', $6, $7, $8, $9, $10)
            "#,
            &[
                &issue_id,
                &params.project_id,
                &seq_num,
                &params.title.trim(),
                &params.description,
                &params.priority,
                &params.workflow_id,
                &params.repository_id,
                &params.base_branch,
                &params.created_by,
            ],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        let sug_json =
            serde_json::to_value(params.suggestions).unwrap_or_else(|_| serde_json::json!({}));
        tx.execute(
            r#"
            INSERT INTO issue_triage_items (
                issue_id, project_id, triage_status, source, external_ref, suggestions_json
            ) VALUES ($1, $2, 'pending', $3, $4, $5)
            "#,
            &[
                &issue_id,
                &params.project_id,
                &params.source,
                &params.external_ref,
                &sug_json,
            ],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;

        let sql = format!("{TRIAGE_SELECT} WHERE t.issue_id = $1");
        let row = tx
            .query_one(&sql, &[&issue_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row_to_summary(&row))
    }

    /// 列出项目的分诊队列（先自动唤醒已到期的 `snoozed` 条目）。
    pub async fn list_for_project(
        &self,
        project_id: Uuid,
        triage_status: Option<&str>,
    ) -> Result<Vec<TriageItemSummary>, StorageError> {
        let _ = self.wake_due_snoozed(Some(project_id)).await?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "{TRIAGE_SELECT} WHERE t.project_id = $1 AND ($2::text IS NULL OR t.triage_status = $2) ORDER BY CASE WHEN t.triage_status = 'pending' THEN 0 ELSE 1 END, t.updated_at DESC"
        );
        let rows = client
            .query(&sql, &[&project_id, &triage_status])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(row_to_summary).collect())
    }

    /// 读取单条分诊记录详情。
    pub async fn get_by_issue_id(
        &self,
        issue_id: Uuid,
    ) -> Result<Option<TriageItemSummary>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("{TRIAGE_SELECT} WHERE t.issue_id = $1");
        let row = client
            .query_opt(&sql, &[&issue_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(row_to_summary))
    }

    /// 原子处置分诊项：同步更新分诊状态与底层 `issues.status`（以及可选接受的推荐字段）。
    pub async fn decide(
        &self,
        params: DecideTriageParams<'_>,
    ) -> Result<TriageItemSummary, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        if let Some(dup_id) = params.duplicate_of_issue_id {
            if dup_id == params.issue_id {
                return Err(StorageError::InvalidInput(
                    "分诊需求不能标记为自身的重复项".to_string(),
                ));
            }
            let same_proj = tx
                .query_opt(
                    "SELECT id FROM issues WHERE id = $1 AND project_id = (SELECT project_id FROM issue_triage_items WHERE issue_id = $2)",
                    &[&dup_id, &params.issue_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            if same_proj.is_none() {
                return Err(StorageError::InvalidInput(
                    "重复目标需求不存在或不属于同一项目".to_string(),
                ));
            }
        }

        let updated_t = tx
            .query_opt(
                r#"
                UPDATE issue_triage_items
                SET triage_status = $2,
                    duplicate_of_issue_id = COALESCE($3, duplicate_of_issue_id),
                    snoozed_until = $4,
                    decided_by = $5,
                    decided_at = CASE WHEN $2 = 'pending' THEN NULL ELSE NOW() END,
                    updated_at = NOW()
                WHERE issue_id = $1
                RETURNING issue_id
                "#,
                &[
                    &params.issue_id,
                    &params.next_triage_status,
                    &params.duplicate_of_issue_id,
                    &params.snoozed_until,
                    &params.decided_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if updated_t.is_none() {
            return Err(StorageError::NotFound("分诊记录不存在".to_string()));
        }

        if params.target_issue_status.is_some()
            || params.apply_workflow_id.is_some()
            || params.apply_priority.is_some()
        {
            tx.execute(
                r#"
                UPDATE issues
                SET status = COALESCE($2, status),
                    workflow_id = COALESCE($3, workflow_id),
                    priority = COALESCE($4, priority),
                    updated_at = NOW()
                WHERE id = $1
                "#,
                &[
                    &params.issue_id,
                    &params.target_issue_status,
                    &params.apply_workflow_id,
                    &params.apply_priority,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }

        let sql = format!("{TRIAGE_SELECT} WHERE t.issue_id = $1");
        let row = tx
            .query_one(&sql, &[&params.issue_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row_to_summary(&row))
    }

    /// 删除分诊项：未接受项连带删除底层 `triage` Issue；已接受项仅删除分诊元数据以保留主 Issue。
    pub async fn delete_item(
        &self,
        project_id: Uuid,
        issue_id: Uuid,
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
        let cur = tx
            .query_opt(
                "SELECT triage_status FROM issue_triage_items WHERE project_id = $1 AND issue_id = $2",
                &[&project_id, &issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(row) = cur else {
            return Ok(false);
        };
        let status: String = row.get("triage_status");
        if status == "accepted" {
            tx.execute(
                "DELETE FROM issue_triage_items WHERE project_id = $1 AND issue_id = $2",
                &[&project_id, &issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        } else {
            tx.execute(
                "DELETE FROM issues WHERE project_id = $1 AND id = $2",
                &[&project_id, &issue_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }

    /// 唤醒所有暂缓时间已到期的分诊条目回 `pending`。
    pub async fn wake_due_snoozed(&self, project_id: Option<Uuid>) -> Result<u64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                UPDATE issue_triage_items
                SET triage_status = 'pending', snoozed_until = NULL, updated_at = NOW()
                WHERE triage_status = 'snoozed'
                  AND snoozed_until IS NOT NULL
                  AND snoozed_until <= NOW()
                  AND ($1::uuid IS NULL OR project_id = $1)
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n)
    }
}
