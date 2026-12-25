//! AI 对话工作台会话、消息流、Steer 控制、生成审批与附件仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// AI 工作台对话会话行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantSessionRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub workspace_run_id: Option<Uuid>,
    pub executor_id: String,
    pub model: String,
    pub reasoning_effort: String,
    pub permission_mode: String,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_cost_usd: f64,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AssistantSessionRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            user_id: r.get("user_id"),
            project_id: r.get("project_id"),
            title: r.get("title"),
            repository_id: r.get("repository_id"),
            base_branch: r.get("base_branch"),
            workspace_run_id: r.get("workspace_run_id"),
            executor_id: r.get("executor_id"),
            model: r.get("model"),
            reasoning_effort: r.get("reasoning_effort"),
            permission_mode: r.get("permission_mode"),
            total_input_tokens: r.get("total_input_tokens"),
            total_output_tokens: r.get("total_output_tokens"),
            total_cost_usd: r.get("total_cost_usd"),
            archived_at: r.get("archived_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// AI 工作台单条消息行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantMessageRow {
    pub id: Uuid,
    pub session_id: Uuid,
    pub role: String,
    pub content: String,
    pub executor_id: String,
    pub model: String,
    pub refs_json: serde_json::Value,
    pub activity_json: serde_json::Value,
    pub assets_json: serde_json::Value,
    pub token_usage_json: serde_json::Value,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

impl AssistantMessageRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            session_id: r.get("session_id"),
            role: r.get("role"),
            content: r.get("content"),
            executor_id: r.get("executor_id"),
            model: r.get("model"),
            refs_json: r.get("refs_json"),
            activity_json: r.get("activity_json"),
            assets_json: r.get("assets_json"),
            token_usage_json: r.get("token_usage_json"),
            status: r.get("status"),
            created_at: r.get("created_at"),
        }
    }
}

/// 对话生成任务状态行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantGenerationRow {
    pub id: Uuid,
    pub session_id: Uuid,
    pub user_message_id: Option<Uuid>,
    pub assistant_message_id: Option<Uuid>,
    pub status: String,
    pub steer_text: Option<String>,
    pub approval_payload: Option<serde_json::Value>,
    pub approved_decision: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// AI 对话工作台仓储。
#[derive(Clone)]
pub struct AssistantRepo {
    pool: Pool,
}

impl AssistantRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        user_id: Uuid,
        project_id: Option<Uuid>,
        title: &str,
        repository_id: Option<Uuid>,
        base_branch: Option<&str>,
        executor_id: &str,
        model: &str,
        reasoning_effort: &str,
        permission_mode: &str,
    ) -> Result<AssistantSessionRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO assistant_sessions (
                    id, user_id, project_id, title, repository_id, base_branch,
                    executor_id, model, reasoning_effort, permission_mode
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                RETURNING *
                "#,
                &[
                    &id,
                    &user_id,
                    &project_id,
                    &title,
                    &repository_id,
                    &base_branch,
                    &executor_id,
                    &model,
                    &reasoning_effort,
                    &permission_mode,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(AssistantSessionRow::from_row(&r))
    }

    pub async fn list_sessions(
        &self,
        user_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<AssistantSessionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT * FROM assistant_sessions
                WHERE user_id = $1 AND archived_at IS NULL
                  AND ($2::uuid IS NULL OR project_id = $2)
                ORDER BY updated_at DESC
                LIMIT 100
                "#,
                &[&user_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(AssistantSessionRow::from_row).collect())
    }

    pub async fn get_session(
        &self,
        id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<AssistantSessionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT * FROM assistant_sessions WHERE id = $1 AND user_id = $2",
                &[&id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(AssistantSessionRow::from_row))
    }

    pub async fn bind_workspace_run(
        &self,
        session_id: Uuid,
        run_id: Uuid,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE assistant_sessions SET workspace_run_id = $2, updated_at = NOW() WHERE id = $1",
                &[&session_id, &run_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_session(&self, id: Uuid, user_id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM assistant_sessions WHERE id = $1 AND user_id = $2",
                &[&id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn append_message(
        &self,
        session_id: Uuid,
        role: &str,
        content: &str,
        executor_id: &str,
        model: &str,
        refs_json: serde_json::Value,
        activity_json: serde_json::Value,
        assets_json: serde_json::Value,
        token_usage_json: serde_json::Value,
        in_tok: i64,
        out_tok: i64,
        cost_usd: f64,
    ) -> Result<AssistantMessageRow, StorageError> {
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
        let r = tx
            .query_one(
                r#"
                INSERT INTO assistant_messages (
                    id, session_id, role, content, executor_id, model, refs_json,
                    activity_json, assets_json, token_usage_json, status
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'completed')
                RETURNING *
                "#,
                &[
                    &id,
                    &session_id,
                    &role,
                    &content,
                    &executor_id,
                    &model,
                    &refs_json,
                    &activity_json,
                    &assets_json,
                    &token_usage_json,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.execute(
            r#"
            UPDATE assistant_sessions
            SET total_input_tokens = total_input_tokens + $2,
                total_output_tokens = total_output_tokens + $3,
                total_cost_usd = total_cost_usd + $4,
                updated_at = NOW()
            WHERE id = $1
            "#,
            &[&session_id, &in_tok, &out_tok, &cost_usd],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(AssistantMessageRow::from_row(&r))
    }

    pub async fn list_messages(
        &self,
        session_id: Uuid,
    ) -> Result<Vec<AssistantMessageRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM assistant_messages WHERE session_id = $1 ORDER BY created_at ASC LIMIT 300",
                &[&session_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(AssistantMessageRow::from_row).collect())
    }

    pub async fn create_generation(
        &self,
        session_id: Uuid,
        user_message_id: Option<Uuid>,
        status: &str,
        approval_payload: Option<serde_json::Value>,
    ) -> Result<AssistantGenerationRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO assistant_generations (id, session_id, user_message_id, status, approval_payload)
                VALUES ($1,$2,$3,$4,$5)
                RETURNING id, session_id, user_message_id, assistant_message_id, status, steer_text, approval_payload, approved_decision, error, created_at
                "#,
                &[&id, &session_id, &user_message_id, &status, &approval_payload],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(AssistantGenerationRow {
            id: r.get("id"),
            session_id: r.get("session_id"),
            user_message_id: r.get("user_message_id"),
            assistant_message_id: r.get("assistant_message_id"),
            status: r.get("status"),
            steer_text: r.get("steer_text"),
            approval_payload: r.get("approval_payload"),
            approved_decision: r.get("approved_decision"),
            error: r.get("error"),
            created_at: r.get("created_at"),
        })
    }

    pub async fn steer_or_decide_generation(
        &self,
        gen_id: Uuid,
        user_id: Uuid,
        status: &str,
        steer_text: Option<&str>,
        approved_decision: Option<&str>,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        // 通过所属 session 校验操作者归属，防止跨用户操控他人生成任务。
        let n = client
            .execute(
                r#"
                UPDATE assistant_generations g
                SET status = $3,
                    steer_text = COALESCE($4, g.steer_text),
                    approved_decision = COALESCE($5, g.approved_decision),
                    finished_at = CASE WHEN $3 IN ('completed','cancelled','failed') THEN NOW() ELSE g.finished_at END,
                    updated_at = NOW()
                FROM assistant_sessions s
                WHERE g.id = $1 AND g.session_id = s.id AND s.user_id = $2
                "#,
                &[&gen_id, &user_id, &status, &steer_text, &approved_decision],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn list_generations(
        &self,
        session_id: Uuid,
    ) -> Result<Vec<AssistantGenerationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, session_id, user_message_id, assistant_message_id, status, steer_text, approval_payload, approved_decision, error, created_at FROM assistant_generations WHERE session_id = $1 ORDER BY created_at DESC LIMIT 20",
                &[&session_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| AssistantGenerationRow {
                id: r.get("id"),
                session_id: r.get("session_id"),
                user_message_id: r.get("user_message_id"),
                assistant_message_id: r.get("assistant_message_id"),
                status: r.get("status"),
                steer_text: r.get("steer_text"),
                approval_payload: r.get("approval_payload"),
                approved_decision: r.get("approved_decision"),
                error: r.get("error"),
                created_at: r.get("created_at"),
            })
            .collect())
    }
}
