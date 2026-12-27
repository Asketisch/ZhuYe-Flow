//! 统一实体活动时间线、单层线程化评论分层与双向反向引用仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

/// 统一实体活动行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityActivityRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub entity_type: String,
    pub entity_id: String,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub verb: String,
    pub field_diffs_json: Value,
    pub summary: String,
    pub created_at: DateTime<Utc>,
}

/// 双向实体反向引用行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityReferenceRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub src_type: String,
    pub src_id: String,
    pub src_sub_id: String,
    pub dst_type: String,
    pub dst_id: String,
    pub excerpt: String,
    pub created_at: DateTime<Utc>,
}

/// 线程化评论扩展写入参数。
pub struct NewThreadedCommentParams<'a> {
    pub issue_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub body: &'a str,
    pub parent_comment_id: Option<Uuid>,
    pub entry_kind: &'a str,
    pub visibility: &'a str,
    pub linked_run_id: Option<Uuid>,
}

/// 活动流与反向引用仓储。
#[derive(Clone)]
pub struct ActivityRefsRepo {
    pool: Pool,
}

impl ActivityRefsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 追加一条实体活动记录。
    #[allow(clippy::too_many_arguments)]
    pub async fn record_activity(
        &self,
        project_id: Uuid,
        entity_type: &str,
        entity_id: &str,
        actor_type: &str,
        actor_id: Option<&str>,
        verb: &str,
        field_diffs_json: &Value,
        summary: &str,
    ) -> Result<EntityActivityRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO entity_activities (
                    id, project_id, entity_type, entity_id, actor_type,
                    actor_id, verb, field_diffs_json, summary
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
                RETURNING id, project_id, entity_type, entity_id, actor_type,
                          actor_id, verb, field_diffs_json, summary, created_at
                "#,
                &[
                    &id,
                    &project_id,
                    &entity_type,
                    &entity_id,
                    &actor_type,
                    &actor_id,
                    &verb,
                    field_diffs_json,
                    &summary,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(activity_from_row(row))
    }

    /// 查询指定实体的最近活动流。
    pub async fn list_activities(
        &self,
        project_id: Uuid,
        entity_type: &str,
        entity_id: &str,
        limit: i64,
    ) -> Result<Vec<EntityActivityRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, entity_type, entity_id, actor_type,
                       actor_id, verb, field_diffs_json, summary, created_at
                FROM entity_activities
                WHERE project_id = $1 AND entity_type = $2 AND entity_id = $3
                ORDER BY created_at DESC
                LIMIT $4
                "#,
                &[&project_id, &entity_type, &entity_id, &limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(activity_from_row).collect())
    }

    /// 以整组替换方式同步某个来源对象的出站引用，确保编辑后旧引用自动清理。
    pub async fn replace_references(
        &self,
        project_id: Uuid,
        src_type: &str,
        src_id: &str,
        src_sub_id: &str,
        refs: &[(String, String, String)],
    ) -> Result<(), StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.execute(
            r#"
            DELETE FROM entity_references
            WHERE project_id = $1 AND src_type = $2 AND src_id = $3 AND src_sub_id = $4
            "#,
            &[&project_id, &src_type, &src_id, &src_sub_id],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        for (dst_type, dst_id, excerpt) in refs {
            let id = Uuid::new_v4();
            tx.execute(
                r#"
                INSERT INTO entity_references (
                    id, project_id, src_type, src_id, src_sub_id, dst_type, dst_id, excerpt
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                ON CONFLICT (project_id, src_type, src_id, src_sub_id, dst_type, dst_id)
                DO UPDATE SET excerpt = EXCLUDED.excerpt
                "#,
                &[
                    &id,
                    &project_id,
                    &src_type,
                    &src_id,
                    &src_sub_id,
                    dst_type,
                    dst_id,
                    excerpt,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 查询指向目标实体的全部反向引用（Backlinks）。
    pub async fn list_backlinks(
        &self,
        project_id: Uuid,
        dst_type: &str,
        dst_id: &str,
    ) -> Result<Vec<EntityReferenceRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, src_type, src_id, src_sub_id, dst_type, dst_id, excerpt, created_at
                FROM entity_references
                WHERE project_id = $1 AND dst_type = $2 AND dst_id = $3
                ORDER BY created_at DESC
                LIMIT 100
                "#,
                &[&project_id, &dst_type, &dst_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(ref_from_row).collect())
    }

    /// 写入带线程层级与噪音分层标记的评论（严格限制最多 1 层嵌套）。
    pub async fn add_threaded_comment(
        &self,
        params: NewThreadedCommentParams<'_>,
    ) -> Result<Uuid, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if let Some(pid) = params.parent_comment_id {
            let parent_parent: Option<Option<Uuid>> = client
                .query_opt(
                    "SELECT parent_comment_id FROM issue_comments WHERE id = $1 AND issue_id = $2",
                    &[&pid, &params.issue_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?
                .map(|r| r.get(0));
            match parent_parent {
                None => {
                    return Err(StorageError::NotFound(format!("父评论 {pid} 不存在")));
                }
                Some(Some(_)) => {
                    return Err(StorageError::InvalidInput(
                        "评论线程最多支持 1 层嵌套，请直接回复根评论".to_string(),
                    ));
                }
                Some(None) => {}
            }
        }
        let id = Uuid::new_v4();
        client
            .execute(
                r#"
                INSERT INTO issue_comments (
                    id, issue_id, author_user_id, body,
                    parent_comment_id, entry_kind, visibility, linked_run_id
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                "#,
                &[
                    &id,
                    &params.issue_id,
                    &params.author_user_id,
                    &params.body,
                    &params.parent_comment_id,
                    &params.entry_kind,
                    &params.visibility,
                    &params.linked_run_id,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(id)
    }

    /// 按分层过滤模式与可选可见性读取 Issue 评论（`discussion` / `summary` / `all`）。
    pub async fn list_comments_filtered(
        &self,
        issue_id: Uuid,
        mode: &str,
        visibility: Option<&str>,
    ) -> Result<Vec<ThreadedCommentRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let allowed: &[&str] = match mode {
            "discussion" => &["human_comment"],
            "summary" => &["human_comment", "agent_summary"],
            _ => &[
                "human_comment",
                "agent_summary",
                "agent_trace",
                "system_event",
            ],
        };
        let rows = client
            .query(
                r#"
                SELECT id, issue_id, author_user_id, body, parent_comment_id,
                       entry_kind, visibility, linked_run_id, question_json,
                       question_answer_json, created_at
                FROM issue_comments
                WHERE issue_id = $1
                  AND entry_kind = ANY($2)
                  AND ($3::text IS NULL OR visibility = $3)
                ORDER BY created_at ASC
                "#,
                &[&issue_id, &allowed, &visibility],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| ThreadedCommentRow {
                id: r.get(0),
                issue_id: r.get(1),
                author_user_id: r.get(2),
                body: r.get(3),
                parent_comment_id: r.get(4),
                entry_kind: r.get(5),
                visibility: r.get(6),
                linked_run_id: r.get(7),
                question_json: r.get(8),
                question_answer_json: r.get(9),
                created_at: r.get(10),
            })
            .collect())
    }
}

/// 线程化评论强类型查询行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadedCommentRow {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub author_user_id: Option<Uuid>,
    pub body: String,
    pub parent_comment_id: Option<Uuid>,
    pub entry_kind: String,
    pub visibility: String,
    pub linked_run_id: Option<Uuid>,
    pub question_json: Option<Value>,
    pub question_answer_json: Option<Value>,
    pub created_at: DateTime<Utc>,
}

fn activity_from_row(r: tokio_postgres::Row) -> EntityActivityRow {
    EntityActivityRow {
        id: r.get(0),
        project_id: r.get(1),
        entity_type: r.get(2),
        entity_id: r.get(3),
        actor_type: r.get(4),
        actor_id: r.get(5),
        verb: r.get(6),
        field_diffs_json: r.get(7),
        summary: r.get(8),
        created_at: r.get(9),
    }
}

fn ref_from_row(r: tokio_postgres::Row) -> EntityReferenceRow {
    EntityReferenceRow {
        id: r.get(0),
        project_id: r.get(1),
        src_type: r.get(2),
        src_id: r.get(3),
        src_sub_id: r.get(4),
        dst_type: r.get(5),
        dst_id: r.get(6),
        excerpt: r.get(7),
        created_at: r.get(8),
    }
}
