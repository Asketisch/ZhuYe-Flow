//! 通知机器人通道、投递审计与团队协作室（Rooms）仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 通知机器人配置行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationBotRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub owner_user_id: Option<Uuid>,
    pub scope: String,
    pub channel: String,
    pub name: String,
    #[serde(skip_serializing)]
    pub webhook_url_sealed: String,
    #[serde(skip_serializing)]
    pub secret_sealed: Option<String>,
    pub key_version: i32,
    pub event_types: serde_json::Value,
    pub message_template: String,
    pub write_approval: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl NotificationBotRow {
    pub(crate) fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            owner_user_id: r.get("owner_user_id"),
            scope: r.get("scope"),
            channel: r.get("channel"),
            name: r.get("name"),
            webhook_url_sealed: r.get("webhook_url_sealed"),
            secret_sealed: r.get("secret_sealed"),
            key_version: r.get("key_version"),
            event_types: r.get("event_types"),
            message_template: r.get("message_template"),
            write_approval: r.get("write_approval"),
            enabled: r.get("enabled"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 通知投递记录行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationDeliveryRow {
    pub id: Uuid,
    pub bot_id: Uuid,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub event_type: String,
    pub status: String,
    pub payload: serde_json::Value,
    pub response_code: Option<i32>,
    pub response_body: String,
    pub attempt_count: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 团队多人协作室行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamRoomRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub description: String,
    pub topic: String,
    pub created_by: Option<Uuid>,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 协作室消息行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomMessageRow {
    pub id: Uuid,
    pub room_id: Uuid,
    pub sender_user_id: Option<Uuid>,
    pub sender_type: String,
    pub content: String,
    pub refs_json: serde_json::Value,
    pub artifacts_json: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// 通知机器人与团队协作室仓储。
#[derive(Clone)]
pub struct NotificationsRepo {
    pool: Pool,
}

impl NotificationsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_bot(
        &self,
        id: Uuid,
        project_id: Option<Uuid>,
        owner_user_id: Option<Uuid>,
        scope: &str,
        channel: &str,
        name: &str,
        webhook_url_sealed: &str,
        secret_sealed: Option<&str>,
        key_version: i32,
        event_types: serde_json::Value,
        message_template: &str,
        write_approval: &str,
    ) -> Result<NotificationBotRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO notification_bots (
                    id, project_id, owner_user_id, scope, channel, name, webhook_url_sealed,
                    secret_sealed, key_version, event_types, message_template, write_approval
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
                RETURNING *
                "#,
                &[
                    &id,
                    &project_id,
                    &owner_user_id,
                    &scope,
                    &channel,
                    &name,
                    &webhook_url_sealed,
                    &secret_sealed,
                    &key_version,
                    &event_types,
                    &message_template,
                    &write_approval,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(NotificationBotRow::from_row(&r))
    }

    pub async fn list_bots(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<NotificationBotRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM notification_bots WHERE scope = 'platform' OR ($1::uuid IS NOT NULL AND project_id = $1) ORDER BY created_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(NotificationBotRow::from_row).collect())
    }

    pub async fn get_bot(&self, id: Uuid) -> Result<Option<NotificationBotRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM notification_bots WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(NotificationBotRow::from_row))
    }

    pub async fn delete_bot(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM notification_bots WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    /// 切换通知机器人启用状态。
    pub async fn set_bot_enabled(
        &self,
        id: Uuid,
        enabled: bool,
    ) -> Result<Option<NotificationBotRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "UPDATE notification_bots SET enabled = $2, updated_at = NOW() WHERE id = $1 RETURNING *",
                &[&id, &enabled],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(NotificationBotRow::from_row))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_delivery(
        &self,
        bot_id: Uuid,
        project_id: Option<Uuid>,
        run_id: Option<Uuid>,
        event_type: &str,
        status: &str,
        payload: serde_json::Value,
        response_code: Option<i32>,
        response_body: &str,
    ) -> Result<NotificationDeliveryRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO notification_deliveries (
                    id, bot_id, project_id, run_id, event_type, status, payload, response_code, response_body, attempt_count
                )
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,1)
                RETURNING *
                "#,
                &[&id, &bot_id, &project_id, &run_id, &event_type, &status, &payload, &response_code, &response_body],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(NotificationDeliveryRow {
            id: r.get("id"),
            bot_id: r.get("bot_id"),
            project_id: r.get("project_id"),
            run_id: r.get("run_id"),
            event_type: r.get("event_type"),
            status: r.get("status"),
            payload: r.get("payload"),
            response_code: r.get("response_code"),
            response_body: r.get("response_body"),
            attempt_count: r.get("attempt_count"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_deliveries(
        &self,
        bot_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<NotificationDeliveryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM notification_deliveries WHERE ($1::uuid IS NULL OR bot_id = $1) ORDER BY created_at DESC LIMIT $2",
                &[&bot_id, &limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| NotificationDeliveryRow {
                id: r.get("id"),
                bot_id: r.get("bot_id"),
                project_id: r.get("project_id"),
                run_id: r.get("run_id"),
                event_type: r.get("event_type"),
                status: r.get("status"),
                payload: r.get("payload"),
                response_code: r.get("response_code"),
                response_body: r.get("response_body"),
                attempt_count: r.get("attempt_count"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn create_room(
        &self,
        project_id: Uuid,
        title: &str,
        description: &str,
        topic: &str,
        created_by: Uuid,
    ) -> Result<TeamRoomRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                "INSERT INTO team_rooms (id, project_id, title, description, topic, created_by) VALUES ($1,$2,$3,$4,$5,$6) RETURNING *",
                &[&id, &project_id, &title, &description, &topic, &created_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(TeamRoomRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            title: r.get("title"),
            description: r.get("description"),
            topic: r.get("topic"),
            created_by: r.get("created_by"),
            archived_at: r.get("archived_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_rooms(&self, project_id: Uuid) -> Result<Vec<TeamRoomRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM team_rooms WHERE project_id = $1 AND archived_at IS NULL ORDER BY updated_at DESC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| TeamRoomRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                title: r.get("title"),
                description: r.get("description"),
                topic: r.get("topic"),
                created_by: r.get("created_by"),
                archived_at: r.get("archived_at"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn add_room_message(
        &self,
        room_id: Uuid,
        sender_user_id: Option<Uuid>,
        sender_type: &str,
        content: &str,
        refs_json: serde_json::Value,
        artifacts_json: serde_json::Value,
    ) -> Result<RoomMessageRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                "INSERT INTO room_messages (id, room_id, sender_user_id, sender_type, content, refs_json, artifacts_json) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING *",
                &[&id, &room_id, &sender_user_id, &sender_type, &content, &refs_json, &artifacts_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if let Err(err) = client
            .execute(
                "UPDATE team_rooms SET updated_at = NOW() WHERE id = $1",
                &[&room_id],
            )
            .await
        {
            tracing::warn!(room_id = %room_id, error = %err, "更新协作室 updated_at 失败");
        }
        Ok(RoomMessageRow {
            id: r.get("id"),
            room_id: r.get("room_id"),
            sender_user_id: r.get("sender_user_id"),
            sender_type: r.get("sender_type"),
            content: r.get("content"),
            refs_json: r.get("refs_json"),
            artifacts_json: r.get("artifacts_json"),
            created_at: r.get("created_at"),
        })
    }

    /// 原子登记一次通知派发幂等键；返回 `true` 表示首次派发、`false` 表示已派发过应跳过。
    pub async fn try_claim_dispatch_dedupe(
        &self,
        dedupe_key: &str,
        run_id: Uuid,
        bot_id: Uuid,
        event_type: &str,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "INSERT INTO notification_dispatch_dedupe (dedupe_key, run_id, bot_id, event_type) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
                &[&dedupe_key, &run_id, &bot_id, &event_type],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn list_room_messages(
        &self,
        room_id: Uuid,
    ) -> Result<Vec<RoomMessageRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT * FROM room_messages WHERE room_id = $1 ORDER BY created_at ASC LIMIT 200",
                &[&room_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| RoomMessageRow {
                id: r.get("id"),
                room_id: r.get("room_id"),
                sender_user_id: r.get("sender_user_id"),
                sender_type: r.get("sender_type"),
                content: r.get("content"),
                refs_json: r.get("refs_json"),
                artifacts_json: r.get("artifacts_json"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// 归档删除指定项目协作室。
    pub async fn delete_room(&self, project_id: Uuid, room_id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE team_rooms SET archived_at = NOW(), updated_at = NOW() WHERE id = $1 AND project_id = $2",
                &[&room_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }
}
