//! 三级加密凭据仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 不含密文载荷的脱敏凭据摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialSummaryRow {
    pub id: Uuid,
    pub scope: String,
    pub owner_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub key_version: i32,
    pub masked_preview: String,
    #[serde(default)]
    pub allowed_node_kinds: Vec<String>,
    #[serde(default)]
    pub allowed_executors: Vec<String>,
    #[serde(default)]
    pub sensitive_output_fields: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn json_str_vec(r: &Row, col: &str) -> Vec<String> {
    r.try_get::<_, serde_json::Value>(col)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

impl CredentialSummaryRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            scope: r.get("scope"),
            owner_user_id: r.get("owner_user_id"),
            project_id: r.get("project_id"),
            name: r.get("name"),
            kind: r.get("kind"),
            key_version: r.get("key_version"),
            masked_preview: r.get("masked_preview"),
            allowed_node_kinds: json_str_vec(r, "allowed_node_kinds"),
            allowed_executors: json_str_vec(r, "allowed_executors"),
            sensitive_output_fields: json_str_vec(r, "sensitive_output_fields"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 含密文信封的完整凭据行（仅运行期解密路径使用）。
#[derive(Debug, Clone)]
pub struct CredentialSecretRow {
    pub id: Uuid,
    pub scope: String,
    pub owner_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub key_version: i32,
    pub encrypted_payload: Vec<u8>,
    pub allowed_node_kinds: Vec<String>,
    pub allowed_executors: Vec<String>,
    pub sensitive_output_fields: Vec<String>,
}

/// 凭据仓储。
#[derive(Clone)]
pub struct CredentialsRepo {
    pool: Pool,
}

impl CredentialsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_credential(
        &self,
        id: Uuid,
        scope: &str,
        owner_user_id: Option<Uuid>,
        project_id: Option<Uuid>,
        name: &str,
        kind: &str,
        key_version: i32,
        encrypted_payload: &[u8],
        masked_preview: &str,
    ) -> Result<CredentialSummaryRow, StorageError> {
        self.insert_credential_with_policy(
            id,
            scope,
            owner_user_id,
            project_id,
            name,
            kind,
            key_version,
            encrypted_payload,
            masked_preview,
            &[],
            &[],
            &[],
        )
        .await
    }

    /// 写入带最小权限绑定与敏感输出掩码列表的凭据。
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_credential_with_policy(
        &self,
        id: Uuid,
        scope: &str,
        owner_user_id: Option<Uuid>,
        project_id: Option<Uuid>,
        name: &str,
        kind: &str,
        key_version: i32,
        encrypted_payload: &[u8],
        masked_preview: &str,
        allowed_node_kinds: &[String],
        allowed_executors: &[String],
        sensitive_output_fields: &[String],
    ) -> Result<CredentialSummaryRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let nk_json = serde_json::json!(allowed_node_kinds);
        let ex_json = serde_json::json!(allowed_executors);
        let sf_json = serde_json::json!(sensitive_output_fields);
        let row = client
            .query_one(
                r#"
                INSERT INTO credentials (
                    id, scope, owner_user_id, project_id, name, kind, key_version, encrypted_payload, masked_preview,
                    allowed_node_kinds, allowed_executors, sensitive_output_fields
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                RETURNING id, scope, owner_user_id, project_id, name, kind, key_version, masked_preview,
                          allowed_node_kinds, allowed_executors, sensitive_output_fields, created_at, updated_at
                "#,
                &[
                    &id,
                    &scope,
                    &owner_user_id,
                    &project_id,
                    &name,
                    &kind,
                    &key_version,
                    &encrypted_payload,
                    &masked_preview,
                    &nk_json,
                    &ex_json,
                    &sf_json,
                ],
            )
            .await
            .map_err(super::users::map_pg_err)?;
        Ok(CredentialSummaryRow::from_row(&row))
    }

    pub async fn list_visible_for_user(
        &self,
        user_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<CredentialSummaryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, scope, owner_user_id, project_id, name, kind, key_version, masked_preview,
                       allowed_node_kinds, allowed_executors, sensitive_output_fields, created_at, updated_at
                FROM credentials
                WHERE (scope = 'user_personal' AND owner_user_id = $1)
                   OR (scope = 'project_shared' AND project_id = $2)
                   OR (scope = 'platform_shared')
                ORDER BY scope, name
                "#,
                &[&user_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(CredentialSummaryRow::from_row).collect())
    }

    /// 按优先级（平台共享 -> 项目共享 -> 个人凭据覆盖）查找运行期可用凭据。
    pub async fn resolve_run_secrets(
        &self,
        triggered_by: Option<Uuid>,
        project_id: Option<Uuid>,
    ) -> Result<Vec<CredentialSecretRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, scope, owner_user_id, project_id, name, kind, key_version, encrypted_payload,
                       allowed_node_kinds, allowed_executors, sensitive_output_fields
                FROM credentials
                WHERE (scope = 'user_personal' AND owner_user_id = $1)
                   OR (scope = 'project_shared' AND project_id = $2)
                   OR (scope = 'platform_shared')
                ORDER BY CASE scope
                    WHEN 'platform_shared' THEN 1
                    WHEN 'project_shared' THEN 2
                    WHEN 'user_personal' THEN 3
                    ELSE 0
                END ASC
                "#,
                &[&triggered_by, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| CredentialSecretRow {
                id: r.get("id"),
                scope: r.get("scope"),
                owner_user_id: r.get("owner_user_id"),
                project_id: r.get("project_id"),
                name: r.get("name"),
                kind: r.get("kind"),
                key_version: r.get("key_version"),
                encrypted_payload: r.get("encrypted_payload"),
                allowed_node_kinds: json_str_vec(r, "allowed_node_kinds"),
                allowed_executors: json_str_vec(r, "allowed_executors"),
                sensitive_output_fields: json_str_vec(r, "sensitive_output_fields"),
            })
            .collect())
    }

    pub async fn get_secret_by_id(
        &self,
        id: Uuid,
    ) -> Result<Option<CredentialSecretRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, scope, owner_user_id, project_id, name, kind, key_version, encrypted_payload,
                       allowed_node_kinds, allowed_executors, sensitive_output_fields
                FROM credentials WHERE id = $1
                "#,
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| CredentialSecretRow {
            id: r.get("id"),
            scope: r.get("scope"),
            owner_user_id: r.get("owner_user_id"),
            project_id: r.get("project_id"),
            name: r.get("name"),
            kind: r.get("kind"),
            key_version: r.get("key_version"),
            encrypted_payload: r.get("encrypted_payload"),
            allowed_node_kinds: json_str_vec(&r, "allowed_node_kinds"),
            allowed_executors: json_str_vec(&r, "allowed_executors"),
            sensitive_output_fields: json_str_vec(&r, "sensitive_output_fields"),
        }))
    }

    pub async fn get_summary(
        &self,
        id: Uuid,
    ) -> Result<Option<CredentialSummaryRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, scope, owner_user_id, project_id, name, kind, key_version, masked_preview,
                       allowed_node_kinds, allowed_executors, sensitive_output_fields, created_at, updated_at
                FROM credentials WHERE id = $1
                "#,
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(CredentialSummaryRow::from_row))
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute("DELETE FROM credentials WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }
}
