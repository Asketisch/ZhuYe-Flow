//! 通知机器人与团队协作室的授权查询扩展方法（配合控制面 RBAC 收口）。

use uuid::Uuid;

use crate::StorageError;
use crate::repos::notifications::{
    NotificationBotRow, NotificationDeliveryRow, NotificationsRepo, TeamRoomRow,
};

impl NotificationsRepo {
    /// 按用户身份作用域列出可见机器人（非管理员不得无过滤拉取他项目机器人）。
    pub async fn list_bots_for_user(
        &self,
        user_id: Uuid,
        is_admin: bool,
        project_id: Option<Uuid>,
    ) -> Result<Vec<NotificationBotRow>, StorageError> {
        if project_id.is_some() {
            return self.list_bots(project_id).await;
        }
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = if is_admin {
            client
                .query(
                    "SELECT * FROM notification_bots ORDER BY created_at DESC",
                    &[],
                )
                .await
        } else {
            client
                .query(
                    r#"
                    SELECT DISTINCT b.* FROM notification_bots b
                    LEFT JOIN project_members pm ON pm.project_id = b.project_id AND pm.user_id = $1
                    WHERE b.scope = 'platform'
                       OR b.owner_user_id = $1
                       OR pm.user_id IS NOT NULL
                    ORDER BY b.created_at DESC
                    "#,
                    &[&user_id],
                )
                .await
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(NotificationBotRow::from_row).collect())
    }

    /// 按主键读取协作室（供消息读写前校验所属项目权限）。
    pub async fn get_room(&self, room_id: Uuid) -> Result<Option<TeamRoomRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt("SELECT * FROM team_rooms WHERE id = $1", &[&room_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| TeamRoomRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            title: r.get("title"),
            description: r.get("description"),
            topic: r.get("topic"),
            created_by: r.get("created_by"),
            archived_at: r.get("archived_at"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }))
    }

    /// 按用户身份作用域列出可见通知投递审计记录。
    pub async fn list_deliveries_for_user(
        &self,
        user_id: Uuid,
        is_admin: bool,
        bot_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<NotificationDeliveryRow>, StorageError> {
        if is_admin {
            return self.list_deliveries(bot_id, limit).await;
        }
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT d.* FROM notification_deliveries d
                JOIN notification_bots b ON b.id = d.bot_id
                LEFT JOIN project_members pm ON pm.project_id = b.project_id AND pm.user_id = $1
                WHERE ($2::uuid IS NULL OR d.bot_id = $2)
                  AND (b.owner_user_id = $1 OR pm.user_id IS NOT NULL)
                ORDER BY d.created_at DESC
                LIMIT $3
                "#,
                &[&user_id, &bot_id, &limit.clamp(1, 200)],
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
}
