//! 个人偏好、Git SSH/HTTP 凭据、平台主机信任及账号安全仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use super::users::map_pg_err;
use crate::StorageError;

/// 用户 Git 凭据摘要记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserGitCredRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub kind: String,
    pub label: String,
    pub host: String,
    pub username: String,
    pub public_key: String,
    #[serde(skip_serializing)]
    pub secret_sealed: String,
    pub key_version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl UserGitCredRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            user_id: r.get("user_id"),
            kind: r.get("kind"),
            label: r.get("label"),
            host: r.get("host"),
            username: r.get("username"),
            public_key: r.get("public_key"),
            secret_sealed: r.get("secret_sealed"),
            key_version: r.get("key_version"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 平台受信任主机指纹 / TLS 证书固定记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostTrustRow {
    pub id: Uuid,
    pub kind: String,
    pub host: String,
    pub port: i32,
    pub fingerprint: String,
    pub pinned_cert_pem: String,
    pub enabled: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// 个人偏好、Git 凭据、API Token 保管及平台安全配置仓储。
#[derive(Clone)]
pub struct TokensCredsRepo {
    pool: Pool,
}

impl TokensCredsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn get_user_preferences(
        &self,
        user_id: Uuid,
    ) -> Result<serde_json::Value, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                "SELECT preferences_json FROM users WHERE id = $1",
                &[&user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(r.get("preferences_json"))
    }

    pub async fn update_user_preferences(
        &self,
        user_id: Uuid,
        prefs: serde_json::Value,
    ) -> Result<serde_json::Value, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                "UPDATE users SET preferences_json = preferences_json || $2::jsonb, updated_at = NOW() WHERE id = $1 RETURNING preferences_json",
                &[&user_id, &prefs],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(r.get("preferences_json"))
    }

    pub async fn set_api_token_sealed(
        &self,
        token_id: Uuid,
        description: &str,
        sealed: &str,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE api_tokens SET description = $2, token_sealed = $3 WHERE id = $1",
                &[&token_id, &description, &sealed],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn get_api_token_sealed(
        &self,
        user_id: Uuid,
        token_id: Uuid,
    ) -> Result<Option<String>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT token_sealed FROM api_tokens WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
                &[&token_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.and_then(|r| r.get("token_sealed")))
    }

    pub async fn set_user_active(&self, user_id: Uuid, active: bool) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute(
                "UPDATE users SET is_active = $2, updated_at = NOW() WHERE id = $1",
                &[&user_id, &active],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    pub async fn reset_user_password(
        &self,
        user_id: Uuid,
        password_hash: &str,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute(
                "UPDATE users SET password_hash = $2, updated_at = NOW() WHERE id = $1",
                &[&user_id, &password_hash],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    pub async fn set_user_github_token(
        &self,
        user_id: Uuid,
        sealed: Option<&str>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                "UPDATE users SET github_token_sealed = $2, updated_at = NOW() WHERE id = $1",
                &[&user_id, &sealed],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn list_git_credentials(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<UserGitCredRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, user_id, kind, label, host, username, public_key, secret_sealed, key_version, created_at, updated_at FROM user_git_credentials WHERE user_id = $1 ORDER BY created_at DESC",
                &[&user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(UserGitCredRow::from_row).collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_git_credential(
        &self,
        user_id: Uuid,
        kind: &str,
        label: &str,
        host: &str,
        username: &str,
        public_key: &str,
        secret_sealed: &str,
        key_version: i32,
    ) -> Result<UserGitCredRow, StorageError> {
        self.upsert_git_credential_with_id(
            Uuid::new_v4(),
            user_id,
            kind,
            label,
            host,
            username,
            public_key,
            secret_sealed,
            key_version,
        )
        .await
    }

    /// 使用调用方预生成的固定 UUID 写入个人 Git 凭据，确保与 AES-GCM 加密 AAD 严格一致。
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_git_credential_with_id(
        &self,
        id: Uuid,
        user_id: Uuid,
        kind: &str,
        label: &str,
        host: &str,
        username: &str,
        public_key: &str,
        secret_sealed: &str,
        key_version: i32,
    ) -> Result<UserGitCredRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO user_git_credentials (id, user_id, kind, label, host, username, public_key, secret_sealed, key_version)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                RETURNING id, user_id, kind, label, host, username, public_key, secret_sealed, key_version, created_at, updated_at
                "#,
                &[&id, &user_id, &kind, &label, &host, &username, &public_key, &secret_sealed, &key_version],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(UserGitCredRow::from_row(&r))
    }

    pub async fn delete_git_credential(
        &self,
        user_id: Uuid,
        cred_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM user_git_credentials WHERE id = $1 AND user_id = $2",
                &[&cred_id, &user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn list_host_trust(&self) -> Result<Vec<HostTrustRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, kind, host, port, fingerprint, pinned_cert_pem, enabled, created_by, created_at FROM platform_host_trust ORDER BY created_at DESC",
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| HostTrustRow {
                id: r.get("id"),
                kind: r.get("kind"),
                host: r.get("host"),
                port: r.get("port"),
                fingerprint: r.get("fingerprint"),
                pinned_cert_pem: r.get("pinned_cert_pem"),
                enabled: r.get("enabled"),
                created_by: r.get("created_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn upsert_host_trust(
        &self,
        kind: &str,
        host: &str,
        port: i32,
        fingerprint: &str,
        pinned_cert_pem: &str,
        created_by: Uuid,
    ) -> Result<HostTrustRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO platform_host_trust (id, kind, host, port, fingerprint, pinned_cert_pem, created_by)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (kind, host, port) DO UPDATE SET
                    fingerprint = EXCLUDED.fingerprint,
                    pinned_cert_pem = EXCLUDED.pinned_cert_pem,
                    enabled = TRUE
                RETURNING id, kind, host, port, fingerprint, pinned_cert_pem, enabled, created_by, created_at
                "#,
                &[&id, &kind, &host, &port, &fingerprint, &pinned_cert_pem, &created_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(HostTrustRow {
            id: r.get("id"),
            kind: r.get("kind"),
            host: r.get("host"),
            port: r.get("port"),
            fingerprint: r.get("fingerprint"),
            pinned_cert_pem: r.get("pinned_cert_pem"),
            enabled: r.get("enabled"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
        })
    }

    pub async fn delete_host_trust(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute("DELETE FROM platform_host_trust WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT value FROM platform_settings WHERE key = $1",
                &[&key],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| r.get("value")))
    }

    pub async fn put_setting(
        &self,
        key: &str,
        value: serde_json::Value,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO platform_settings (key, value)
                VALUES ($1, $2)
                ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()
                "#,
                &[&key, &value],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
