//! 全 Agent 模型端点配置仓储（三级作用域、密文 API Key 与模型清单缓存）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::ExecutorModelConfigSummary;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// 含可选密文信封的完整配置行（仅运行期解密与在线拉取鉴权路径使用）。
#[derive(Debug, Clone)]
pub struct ExecutorModelConfigSecretRow {
    pub id: Uuid,
    pub scope: String,
    pub owner_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub executor_id: String,
    pub api_protocol: String,
    pub base_url: String,
    pub encrypted_api_key: Option<Vec<u8>>,
    pub key_version: i32,
    pub api_key_preview: String,
    pub default_model: String,
    pub models: Vec<String>,
    pub models_fetched_at: Option<DateTime<Utc>>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 写入或更新执行器模型配置的参数包。
pub struct UpsertExecutorConfigParams<'a> {
    pub id: Uuid,
    pub scope: &'a str,
    pub owner_user_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub executor_id: &'a str,
    pub api_protocol: &'a str,
    pub base_url: &'a str,
    pub encrypted_api_key: Option<&'a [u8]>,
    pub key_version: i32,
    pub api_key_preview: &'a str,
    pub default_model: &'a str,
    pub models: &'a [String],
    pub enabled: bool,
}

fn parse_models(r: &Row) -> Vec<String> {
    r.try_get::<_, serde_json::Value>("models_json")
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn row_to_summary(r: &Row) -> ExecutorModelConfigSummary {
    let has_api_key: bool = r.get("has_api_key");
    ExecutorModelConfigSummary {
        id: r.get("id"),
        scope: r.get("scope"),
        owner_user_id: r.get("owner_user_id"),
        project_id: r.get("project_id"),
        executor_id: r.get("executor_id"),
        api_protocol: r.get("api_protocol"),
        base_url: r.get("base_url"),
        has_api_key,
        api_key_preview: r.get("api_key_preview"),
        default_model: r.get("default_model"),
        models: parse_models(r),
        models_fetched_at: r.get("models_fetched_at"),
        enabled: r.get("enabled"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

fn row_to_secret(r: &Row) -> ExecutorModelConfigSecretRow {
    ExecutorModelConfigSecretRow {
        id: r.get("id"),
        scope: r.get("scope"),
        owner_user_id: r.get("owner_user_id"),
        project_id: r.get("project_id"),
        executor_id: r.get("executor_id"),
        api_protocol: r.get("api_protocol"),
        base_url: r.get("base_url"),
        encrypted_api_key: r.get("encrypted_api_key"),
        key_version: r.get("key_version"),
        api_key_preview: r.get("api_key_preview"),
        default_model: r.get("default_model"),
        models: parse_models(r),
        models_fetched_at: r.get("models_fetched_at"),
        enabled: r.get("enabled"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
    }
}

/// 全 Agent 模型端点配置仓储。
#[derive(Clone)]
pub struct ExecutorConfigsRepo {
    pool: Pool,
}

impl ExecutorConfigsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 按作用域与 `executor_id` 查找现有配置（含密文，供更新时复用 ID 作为 Vault AAD）。
    pub async fn find_by_scope_and_executor(
        &self,
        scope: &str,
        owner_user_id: Option<Uuid>,
        project_id: Option<Uuid>,
        executor_id: &str,
    ) -> Result<Option<ExecutorModelConfigSecretRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = match scope {
            "user_personal" => {
                client
                    .query_opt(
                        r#"
                        SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol,
                               base_url, encrypted_api_key, key_version, api_key_preview,
                               default_model, models_json, models_fetched_at, enabled, created_at, updated_at
                        FROM executor_model_configs
                        WHERE scope = 'user_personal' AND owner_user_id = $1 AND executor_id = $2
                        "#,
                        &[&owner_user_id, &executor_id],
                    )
                    .await
            }
            "project_shared" => {
                client
                    .query_opt(
                        r#"
                        SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol,
                               base_url, encrypted_api_key, key_version, api_key_preview,
                               default_model, models_json, models_fetched_at, enabled, created_at, updated_at
                        FROM executor_model_configs
                        WHERE scope = 'project_shared' AND project_id = $1 AND executor_id = $2
                        "#,
                        &[&project_id, &executor_id],
                    )
                    .await
            }
            _ => {
                client
                    .query_opt(
                        r#"
                        SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol,
                               base_url, encrypted_api_key, key_version, api_key_preview,
                               default_model, models_json, models_fetched_at, enabled, created_at, updated_at
                        FROM executor_model_configs
                        WHERE scope = 'platform_shared' AND executor_id = $1
                        "#,
                        &[&executor_id],
                    )
                    .await
            }
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(row_to_secret))
    }

    /// 写入或更新执行器模型配置并返回脱敏摘要（主键需由调用方按作用域复用或新建）。
    pub async fn upsert(
        &self,
        p: UpsertExecutorConfigParams<'_>,
    ) -> Result<ExecutorModelConfigSummary, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let models_json = serde_json::json!(p.models);
        let row = client
            .query_one(
                r#"
                INSERT INTO executor_model_configs (
                    id, scope, owner_user_id, project_id, executor_id, api_protocol, base_url,
                    encrypted_api_key, key_version, api_key_preview, default_model, models_json, enabled
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
                ON CONFLICT (id) DO UPDATE SET
                    api_protocol = EXCLUDED.api_protocol,
                    base_url = EXCLUDED.base_url,
                    encrypted_api_key = EXCLUDED.encrypted_api_key,
                    key_version = EXCLUDED.key_version,
                    api_key_preview = EXCLUDED.api_key_preview,
                    default_model = EXCLUDED.default_model,
                    models_json = EXCLUDED.models_json,
                    enabled = EXCLUDED.enabled,
                    updated_at = NOW()
                RETURNING id, scope, owner_user_id, project_id, executor_id, api_protocol, base_url,
                          (encrypted_api_key IS NOT NULL) AS has_api_key,
                          api_key_preview, default_model, models_json, models_fetched_at,
                          enabled, created_at, updated_at
                "#,
                &[
                    &p.id,
                    &p.scope,
                    &p.owner_user_id,
                    &p.project_id,
                    &p.executor_id,
                    &p.api_protocol,
                    &p.base_url,
                    &p.encrypted_api_key,
                    &p.key_version,
                    &p.api_key_preview,
                    &p.default_model,
                    &models_json,
                    &p.enabled,
                ],
            )
            .await
            .map_err(super::users::map_pg_err)?;
        Ok(row_to_summary(&row))
    }

    /// 列出用户可见的全部执行器模型配置脱敏摘要（按 平台 -> 项目 -> 个人 优先级升序）。
    pub async fn list_visible_for_user(
        &self,
        user_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Vec<ExecutorModelConfigSummary>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol, base_url,
                       (encrypted_api_key IS NOT NULL) AS has_api_key,
                       api_key_preview, default_model, models_json, models_fetched_at,
                       enabled, created_at, updated_at
                FROM executor_model_configs
                WHERE (scope = 'user_personal' AND owner_user_id = $1)
                   OR (scope = 'project_shared' AND project_id = $2)
                   OR (scope = 'platform_shared')
                ORDER BY CASE scope
                    WHEN 'platform_shared' THEN 1
                    WHEN 'project_shared' THEN 2
                    WHEN 'user_personal' THEN 3
                    ELSE 0
                END ASC, executor_id ASC
                "#,
                &[&user_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(row_to_summary).collect())
    }

    /// 按优先级（平台共享 -> 项目共享 -> 个人覆盖）读取运行期启用配置（含密文）。
    pub async fn resolve_effective_for_run(
        &self,
        triggered_by: Option<Uuid>,
        project_id: Option<Uuid>,
    ) -> Result<Vec<ExecutorModelConfigSecretRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol,
                       base_url, encrypted_api_key, key_version, api_key_preview,
                       default_model, models_json, models_fetched_at, enabled, created_at, updated_at
                FROM executor_model_configs
                WHERE enabled = TRUE
                  AND (
                    (scope = 'user_personal' AND owner_user_id = $1)
                    OR (scope = 'project_shared' AND project_id = $2)
                    OR (scope = 'platform_shared')
                  )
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
        Ok(rows.iter().map(row_to_secret).collect())
    }

    /// 按主键读取完整配置行（含密文，仅鉴权后拉取模型或删除校验使用）。
    pub async fn get_by_id(
        &self,
        id: Uuid,
    ) -> Result<Option<ExecutorModelConfigSecretRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, scope, owner_user_id, project_id, executor_id, api_protocol,
                       base_url, encrypted_api_key, key_version, api_key_preview,
                       default_model, models_json, models_fetched_at, enabled, created_at, updated_at
                FROM executor_model_configs WHERE id = $1
                "#,
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(row_to_secret))
    }

    /// 刷新已拉取的模型清单缓存与时间戳。
    pub async fn update_cached_models(
        &self,
        id: Uuid,
        models: &[String],
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let models_json = serde_json::json!(models);
        let affected = client
            .execute(
                "UPDATE executor_model_configs SET models_json = $2, models_fetched_at = NOW(), updated_at = NOW() WHERE id = $1",
                &[&id, &models_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }

    /// 按主键删除配置记录。
    pub async fn delete(&self, id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let affected = client
            .execute("DELETE FROM executor_model_configs WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(affected > 0)
    }
}
