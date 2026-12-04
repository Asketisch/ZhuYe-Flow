//! 用户、会话与 API Token 仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 用户记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRow {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub platform_role: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl UserRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            email: r.get("email"),
            display_name: r.get("display_name"),
            password_hash: r.get("password_hash"),
            platform_role: r.get("platform_role"),
            is_active: r.get("is_active"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// API Token 摘要记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiTokenRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub token_prefix: String,
    #[serde(skip_serializing)]
    pub token_hash: String,
    pub scopes: serde_json::Value,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl ApiTokenRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            user_id: r.get("user_id"),
            project_id: r.get("project_id"),
            name: r.get("name"),
            token_prefix: r.get("token_prefix"),
            token_hash: r.get("token_hash"),
            scopes: r.get("scopes"),
            last_used_at: r.get("last_used_at"),
            expires_at: r.get("expires_at"),
            revoked_at: r.get("revoked_at"),
            created_at: r.get("created_at"),
        }
    }
}

/// 用户与认证仓储。
#[derive(Clone)]
pub struct UsersRepo {
    pool: Pool,
}

impl UsersRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn count_users(&self) -> Result<i64, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one("SELECT COUNT(*) FROM users", &[])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.get(0))
    }

    pub async fn create_user(
        &self,
        email: &str,
        display_name: &str,
        password_hash: &str,
        platform_role: &str,
    ) -> Result<UserRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO users (id, email, display_name, password_hash, platform_role)
                VALUES ($1, $2, $3, $4, $5)
                RETURNING id, email, display_name, password_hash, platform_role, is_active, created_at, updated_at
                "#,
                &[&id, &email, &display_name, &password_hash, &platform_role],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(UserRow::from_row(&row))
    }

    pub async fn find_by_email(&self, email: &str) -> Result<Option<UserRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, email, display_name, password_hash, platform_role, is_active, created_at, updated_at FROM users WHERE email = $1",
                &[&email],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(UserRow::from_row))
    }

    pub async fn find_by_id(&self, id: Uuid) -> Result<Option<UserRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, email, display_name, password_hash, platform_role, is_active, created_at, updated_at FROM users WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(UserRow::from_row))
    }

    pub async fn list_users(&self) -> Result<Vec<UserRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, email, display_name, password_hash, platform_role, is_active, created_at, updated_at FROM users ORDER BY created_at ASC",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(UserRow::from_row).collect())
    }

    pub async fn create_api_token(
        &self,
        user_id: Uuid,
        project_id: Option<Uuid>,
        name: &str,
        token_prefix: &str,
        token_hash: &str,
        scopes: serde_json::Value,
    ) -> Result<ApiTokenRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO api_tokens (id, user_id, project_id, name, token_prefix, token_hash, scopes)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                RETURNING id, user_id, project_id, name, token_prefix, token_hash, scopes, last_used_at, expires_at, revoked_at, created_at
                "#,
                &[&id, &user_id, &project_id, &name, &token_prefix, &token_hash, &scopes],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ApiTokenRow::from_row(&row))
    }

    pub async fn find_active_api_token(
        &self,
        token_hash: &str,
    ) -> Result<Option<ApiTokenRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, user_id, project_id, name, token_prefix, token_hash, scopes, last_used_at, expires_at, revoked_at, created_at
                FROM api_tokens
                WHERE token_hash = $1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > NOW())
                "#,
                &[&token_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ApiTokenRow::from_row))
    }

    pub async fn list_user_api_tokens(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<ApiTokenRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, user_id, project_id, name, token_prefix, token_hash, scopes, last_used_at, expires_at, revoked_at, created_at
                FROM api_tokens WHERE user_id = $1 ORDER BY created_at DESC
                "#,
                &[&user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ApiTokenRow::from_row).collect())
    }

    pub async fn revoke_api_token(
        &self,
        user_id: Uuid,
        token_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute(
                "UPDATE api_tokens SET revoked_at = NOW() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
                &[&token_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    pub async fn create_session(
        &self,
        user_id: Uuid,
        refresh_token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<Uuid, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "INSERT INTO user_sessions (id, user_id, refresh_token_hash, expires_at) VALUES ($1, $2, $3, $4)",
                &[&id, &user_id, &refresh_token_hash, &expires_at],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(id)
    }

    pub async fn find_active_session_user(
        &self,
        refresh_token_hash: &str,
    ) -> Result<Option<(Uuid, Uuid)>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, user_id FROM user_sessions WHERE refresh_token_hash = $1 AND revoked_at IS NULL AND expires_at > NOW()",
                &[&refresh_token_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| (r.get(0), r.get(1))))
    }

    pub async fn revoke_session(&self, session_id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE user_sessions SET revoked_at = NOW() WHERE id = $1",
                &[&session_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn revoke_session_by_hash(
        &self,
        refresh_token_hash: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE user_sessions SET revoked_at = NOW() WHERE refresh_token_hash = $1",
                &[&refresh_token_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}

pub(crate) fn map_pg_err(err: tokio_postgres::Error) -> StorageError {
    if let Some(db) = err.as_db_error()
        && db.code().code() == "23505"
    {
        return StorageError::Conflict(db.message().to_string());
    }
    StorageError::Backend(err.to_string())
}
