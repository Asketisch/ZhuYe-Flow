//! 团队需求工作项与评论仓储（衔接代码仓库、工作流与交付 Run）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 需求工作项数据库行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub seq_num: i32,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub workflow_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub latest_run_id: Option<Uuid>,
    pub delivery_url: Option<String>,
    pub assignee_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl IssueRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            seq_num: r.get("seq_num"),
            title: r.get("title"),
            description: r.get("description"),
            status: r.get("status"),
            priority: r.get("priority"),
            workflow_id: r.get("workflow_id"),
            repository_id: r.get("repository_id"),
            base_branch: r.get("base_branch"),
            latest_run_id: r.get("latest_run_id"),
            delivery_url: r.get("delivery_url"),
            assignee_id: r.get("assignee_id"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 需求评论行（可选附带线程、可见性及结构化澄清提问卡片与回答）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueCommentRow {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub body: String,
    pub parent_comment_id: Option<Uuid>,
    pub entry_kind: String,
    pub visibility: String,
    pub linked_run_id: Option<Uuid>,
    pub question_json: Option<serde_json::Value>,
    pub question_answer_json: Option<serde_json::Value>,
    pub question_answered_at: Option<DateTime<Utc>>,
    pub question_answered_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

const ISSUE_COLS: &str = "id, project_id, seq_num, title, description, status, priority, workflow_id, repository_id, base_branch, latest_run_id, delivery_url, assignee_id, created_by, created_at, updated_at";
const COMMENT_COLS: &str = "id, issue_id, author_user_id, body, parent_comment_id, entry_kind, visibility, linked_run_id, question_json, question_answer_json, question_answered_at, question_answered_by, created_at";

fn comment_from_row(r: &Row) -> IssueCommentRow {
    IssueCommentRow {
        id: r.get("id"),
        issue_id: r.get("issue_id"),
        author_user_id: r.get("author_user_id"),
        body: r.get("body"),
        parent_comment_id: r.get("parent_comment_id"),
        entry_kind: r.get("entry_kind"),
        visibility: r.get("visibility"),
        linked_run_id: r.get("linked_run_id"),
        question_json: r.get("question_json"),
        question_answer_json: r.get("question_answer_json"),
        question_answered_at: r.get("question_answered_at"),
        question_answered_by: r.get("question_answered_by"),
        created_at: r.get("created_at"),
    }
}

/// 需求工作项与评论仓储。
#[derive(Clone)]
pub struct IssuesRepo {
    pool: Pool,
}

impl IssuesRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn list_for_project(
        &self,
        project_id: Uuid,
        status: Option<&str>,
    ) -> Result<Vec<IssueRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        // 同表隔离：未显式筛选 status 时默认排除 triage 分诊项，避免污染主看板与统计口径。
        let sql = format!(
            r#"
            SELECT {ISSUE_COLS}
            FROM issues
            WHERE project_id = $1
              AND (($2::text IS NULL AND status <> 'triage') OR status = $2)
            ORDER BY seq_num DESC
            "#
        );
        let rows = client
            .query(&sql, &[&project_id, &status])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(IssueRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<IssueRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {ISSUE_COLS} FROM issues WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(IssueRow::from_row))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        project_id: Uuid,
        title: &str,
        description: &str,
        priority: &str,
        workflow_id: Option<Uuid>,
        repository_id: Option<Uuid>,
        base_branch: Option<&str>,
        assignee_id: Option<Uuid>,
        created_by: Option<Uuid>,
    ) -> Result<IssueRow, StorageError> {
        let id = Uuid::new_v4();
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        // 按项目维度加事务级咨询锁，避免并发创建工作项时算出相同 seq_num 导致唯一约束冲突。
        let lock_key = format!("issue_seq:{project_id}");
        tx.execute("SELECT pg_advisory_xact_lock(hashtext($1))", &[&lock_key])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let seq_row = tx
            .query_one(
                "SELECT COALESCE(MAX(seq_num), 0) + 1 AS next_seq FROM issues WHERE project_id = $1",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let seq_num: i32 = seq_row.get("next_seq");
        let sql = format!(
            r#"
            INSERT INTO issues (
                id, project_id, seq_num, title, description, priority,
                workflow_id, repository_id, base_branch, assignee_id, assignee_type, assignee_ref_id, created_by
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'user', $10, $11)
            RETURNING {ISSUE_COLS}
            "#
        );
        let row = tx
            .query_one(
                &sql,
                &[
                    &id,
                    &project_id,
                    &seq_num,
                    &title.trim(),
                    &description,
                    &priority,
                    &workflow_id,
                    &repository_id,
                    &base_branch,
                    &assignee_id,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueRow::from_row(&row))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update(
        &self,
        id: Uuid,
        title: Option<&str>,
        description: Option<&str>,
        status: Option<&str>,
        priority: Option<&str>,
        workflow_id: Option<Uuid>,
        repository_id: Option<Uuid>,
        base_branch: Option<&str>,
        delivery_url: Option<&str>,
        assignee_id: Option<Uuid>,
    ) -> Result<IssueRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE issues SET
                title = COALESCE($2, title),
                description = COALESCE($3, description),
                status = COALESCE($4, status),
                closed_at = CASE
                    WHEN $4 IN ('done', 'cancelled') THEN COALESCE(closed_at, NOW())
                    WHEN $4 IS NOT NULL THEN NULL
                    ELSE closed_at
                END,
                completed_at = CASE
                    WHEN $4 = 'done' THEN COALESCE(completed_at, NOW())
                    WHEN $4 IS NOT NULL THEN NULL
                    ELSE completed_at
                END,
                priority = COALESCE($5, priority),
                workflow_id = COALESCE($6, workflow_id),
                repository_id = COALESCE($7, repository_id),
                base_branch = COALESCE($8, base_branch),
                delivery_url = COALESCE($9, delivery_url),
                assignee_id = COALESCE($10, assignee_id),
                assignee_type = CASE WHEN $10 IS NOT NULL THEN 'user' ELSE assignee_type END,
                assignee_ref_id = COALESCE($10, assignee_ref_id),
                updated_at = NOW()
            WHERE id = $1
            RETURNING {ISSUE_COLS}
            "#
        );
        let row = client
            .query_opt(
                &sql,
                &[
                    &id,
                    &title,
                    &description,
                    &status,
                    &priority,
                    &workflow_id,
                    &repository_id,
                    &base_branch,
                    &delivery_url,
                    &assignee_id,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        row.as_ref()
            .map(IssueRow::from_row)
            .ok_or_else(|| StorageError::NotFound("需求工作项不存在".to_string()))
    }

    /// 绑定工作项最新派发的 Run 并推进状态为进行中。
    pub async fn bind_dispatched_run(
        &self,
        issue_id: Uuid,
        run_id: Uuid,
    ) -> Result<IssueRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE issues
            SET latest_run_id = $2,
                status = CASE WHEN status IN ('backlog', 'todo', 'blocked') THEN 'in_progress' ELSE status END,
                updated_at = NOW()
            WHERE id = $1
            RETURNING {ISSUE_COLS}
            "#
        );
        let row = client
            .query_opt(&sql, &[&issue_id, &run_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        row.as_ref()
            .map(IssueRow::from_row)
            .ok_or_else(|| StorageError::NotFound("需求工作项不存在".to_string()))
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM issues WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn add_comment(
        &self,
        issue_id: Uuid,
        author_user_id: Option<Uuid>,
        body: &str,
    ) -> Result<IssueCommentRow, StorageError> {
        self.add_comment_with_question(issue_id, author_user_id, body, None)
            .await
    }

    /// 创建评论（可选携带结构化澄清提问卡片定义）。
    pub async fn add_comment_with_question(
        &self,
        issue_id: Uuid,
        author_user_id: Option<Uuid>,
        body: &str,
        question_json: Option<&serde_json::Value>,
    ) -> Result<IssueCommentRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            INSERT INTO issue_comments (id, issue_id, author_user_id, body, question_json)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING {COMMENT_COLS}
            "#
        );
        let row = client
            .query_one(
                &sql,
                &[&id, &issue_id, &author_user_id, &body, &question_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(comment_from_row(&row))
    }

    /// 读取单条评论记录（用于鉴权与结构化答复校验）。
    pub async fn get_comment_by_id(
        &self,
        comment_id: Uuid,
    ) -> Result<Option<IssueCommentRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {COMMENT_COLS} FROM issue_comments WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&comment_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(comment_from_row))
    }

    /// 提交对结构化澄清卡片的答复（仅允许首次回答，防止并发静默覆盖）。
    pub async fn answer_question_comment(
        &self,
        comment_id: Uuid,
        answer_json: &serde_json::Value,
        answered_by: Uuid,
    ) -> Result<IssueCommentRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            UPDATE issue_comments
            SET question_answer_json = $2,
                question_answered_at = NOW(),
                question_answered_by = $3
            WHERE id = $1 AND question_json IS NOT NULL AND question_answered_at IS NULL
            RETURNING {COMMENT_COLS}
            "#
        );
        let row = client
            .query_opt(&sql, &[&comment_id, &answer_json, &answered_by])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if let Some(r) = row.as_ref() {
            return Ok(comment_from_row(r));
        }
        let exists = client
            .query_opt(
                "SELECT question_answered_at FROM issue_comments WHERE id = $1 AND question_json IS NOT NULL",
                &[&comment_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if exists.is_some() {
            Err(StorageError::Conflict(
                "该澄清卡片已回答，禁止覆盖".to_string(),
            ))
        } else {
            Err(StorageError::NotFound(
                "结构化澄清卡片评论不存在".to_string(),
            ))
        }
    }

    pub async fn list_comments(
        &self,
        issue_id: Uuid,
    ) -> Result<Vec<IssueCommentRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "SELECT {COMMENT_COLS} FROM issue_comments WHERE issue_id = $1 ORDER BY created_at ASC"
        );
        let rows = client
            .query(&sql, &[&issue_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(comment_from_row).collect())
    }
}
