//! 内置 ToolHub 工具目录、不可变版本快照与项目治理策略仓储。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::ToolHubSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// `toolhub_tools` 数据库行映射。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolHubToolRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub tags: Value,
    pub runtime_kind: String,
    pub status: String,
    pub latest_version: String,
    pub published_version: Option<String>,
    pub spec_json: Value,
    pub risk_level: String,
    pub readonly: bool,
    pub shared: bool,
    pub is_builtin: bool,
    pub usage_count: i64,
    pub success_count: i64,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ToolHubToolRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            description: r.get("description"),
            category: r.get("category"),
            tags: r.get("tags"),
            runtime_kind: r.get("runtime_kind"),
            status: r.get("status"),
            latest_version: r.get("latest_version"),
            published_version: r.get("published_version"),
            spec_json: r.get("spec_json"),
            risk_level: r.get("risk_level"),
            readonly: r.get("readonly"),
            shared: r.get("shared"),
            is_builtin: r.get("is_builtin"),
            usage_count: r.get("usage_count"),
            success_count: r.get("success_count"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// `toolhub_versions` 不可变版本快照行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolHubVersionRow {
    pub id: Uuid,
    pub tool_id: Uuid,
    pub version: String,
    pub spec_json: Value,
    pub artifact_uri: Option<String>,
    pub artifact_sha256: Option<String>,
    pub test_report: Value,
    pub changelog: String,
    pub source_run_id: Option<Uuid>,
    pub published_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

impl ToolHubVersionRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            tool_id: r.get("tool_id"),
            version: r.get("version"),
            spec_json: r.get("spec_json"),
            artifact_uri: r.get("artifact_uri"),
            artifact_sha256: r.get("artifact_sha256"),
            test_report: r.get("test_report"),
            changelog: r.get("changelog"),
            source_run_id: r.get("source_run_id"),
            published_by: r.get("published_by"),
            created_at: r.get("created_at"),
        }
    }
}

/// 写入或更新 ToolHub 工具及版本的参数包。
pub struct UpsertToolHubParams<'a> {
    pub project_id: Option<Uuid>,
    pub spec: &'a ToolHubSpec,
    pub artifact_uri: Option<&'a str>,
    pub artifact_sha256: Option<&'a str>,
    pub test_report: Value,
    pub changelog: &'a str,
    pub source_run_id: Option<Uuid>,
    pub actor_id: Option<Uuid>,
    pub is_builtin: bool,
    pub publish_now: bool,
}

/// ToolHub 检索过滤参数。
#[derive(Debug, Clone, Default)]
pub struct ToolHubListFilter<'a> {
    pub project_id: Option<Uuid>,
    pub query: Option<&'a str>,
    pub category: Option<&'a str>,
    pub runtime_kind: Option<&'a str>,
    pub status: Option<&'a str>,
    pub published_only: bool,
}

const TOOL_COLS: &str = "id, project_id, key, name, description, category, tags, runtime_kind, status, latest_version, published_version, spec_json, risk_level, readonly, shared, is_builtin, usage_count, success_count, created_by, created_at, updated_at";

/// ToolHub 资产仓储。
#[derive(Clone)]
pub struct ToolHubRepo {
    pub(super) pool: Pool,
}

impl ToolHubRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 事务内幂等写入工具主记录与对应不可变版本快照。
    pub async fn upsert_tool_and_version(
        &self,
        params: UpsertToolHubParams<'_>,
    ) -> Result<ToolHubToolRow, StorageError> {
        let mut spec = params.spec.clone();
        if params.publish_now {
            spec.status = flow_protocol::ToolHubStatus::Published;
        }
        let spec_json =
            serde_json::to_value(&spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let tags_json =
            serde_json::to_value(&spec.tags).map_err(|e| StorageError::Backend(e.to_string()))?;
        let runtime_kind = spec.runtime.kind().as_str();
        let status = spec.status.as_str();
        let risk_level = spec.risk_level.as_str();
        let pub_ver = if params.publish_now || status == "published" {
            Some(spec.version.as_str())
        } else {
            None
        };
        let tool_id = Uuid::new_v4();
        let ver_id = Uuid::new_v4();

        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let sql = format!(
            r#"
            INSERT INTO toolhub_tools (
                id, project_id, key, name, description, category, tags, runtime_kind,
                status, latest_version, published_version, spec_json, risk_level,
                readonly, shared, is_builtin, created_by
            ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)
            ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
            DO UPDATE SET
                name = EXCLUDED.name,
                description = EXCLUDED.description,
                category = EXCLUDED.category,
                tags = EXCLUDED.tags,
                runtime_kind = EXCLUDED.runtime_kind,
                status = CASE WHEN $18 THEN 'published' ELSE EXCLUDED.status END,
                latest_version = EXCLUDED.latest_version,
                published_version = COALESCE(EXCLUDED.published_version, toolhub_tools.published_version),
                spec_json = EXCLUDED.spec_json,
                risk_level = EXCLUDED.risk_level,
                readonly = EXCLUDED.readonly,
                shared = EXCLUDED.shared,
                updated_at = NOW()
            RETURNING {TOOL_COLS}
            "#
        );
        let row = tx
            .query_one(
                &sql,
                &[
                    &tool_id,
                    &params.project_id,
                    &spec.key,
                    &spec.name,
                    &spec.description,
                    &spec.category,
                    &tags_json,
                    &runtime_kind,
                    &status,
                    &spec.version,
                    &pub_ver,
                    &spec_json,
                    &risk_level,
                    &spec.readonly,
                    &spec.shared,
                    &params.is_builtin,
                    &params.actor_id,
                    &params.publish_now,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let saved = ToolHubToolRow::from_row(&row);

        let report_val = if params.test_report.is_object() {
            params.test_report
        } else {
            serde_json::json!({})
        };
        let inserted = tx
            .execute(
                r#"
                INSERT INTO toolhub_versions (
                    id, tool_id, version, spec_json, artifact_uri, artifact_sha256,
                    test_report, changelog, source_run_id, published_by
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                ON CONFLICT (tool_id, version) DO NOTHING
                "#,
                &[
                    &ver_id,
                    &saved.id,
                    &spec.version,
                    &spec_json,
                    &params.artifact_uri,
                    &params.artifact_sha256,
                    &report_val,
                    &params.changelog,
                    &params.source_run_id,
                    &params.actor_id,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if inserted == 0 {
            let existing = tx
                .query_one(
                    "SELECT spec_json, artifact_sha256 FROM toolhub_versions WHERE tool_id = $1 AND version = $2",
                    &[&saved.id, &spec.version],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            let old_spec: serde_json::Value = existing.get(0);
            let old_sha: Option<String> = existing.get(1);
            if old_spec != spec_json
                || (params.artifact_sha256.is_some()
                    && old_sha.as_deref() != params.artifact_sha256)
            {
                return Err(StorageError::Conflict(format!(
                    "ToolHub 版本 `{}`@{} 已存在不可变快照，请递增版本号后重新发布",
                    spec.key, spec.version
                )));
            }
        }

        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(saved)
    }

    /// 列出项目可见的 ToolHub 工具（项目私有优先覆写平台内置与跨项目共享条目）。
    pub async fn list_tools(
        &self,
        filter: ToolHubListFilter<'_>,
    ) -> Result<Vec<ToolHubToolRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let q_like = filter
            .query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let escaped = s
                    .to_ascii_lowercase()
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                format!("%{escaped}%")
            });
        let cat = filter.category.map(str::trim).filter(|s| !s.is_empty());
        let rt = filter.runtime_kind.map(str::trim).filter(|s| !s.is_empty());
        let st = filter.status.map(str::trim).filter(|s| !s.is_empty());

        let sql = format!(
            r#"
            SELECT {TOOL_COLS}
            FROM toolhub_tools
            WHERE (project_id IS NULL OR project_id = $1 OR shared = TRUE)
              AND ($2::text IS NULL OR LOWER(key) LIKE $2 ESCAPE '\' OR LOWER(name) LIKE $2 ESCAPE '\' OR LOWER(description) LIKE $2 ESCAPE '\' OR LOWER(tags::text) LIKE $2 ESCAPE '\')
              AND ($3::text IS NULL OR category = $3)
              AND ($4::text IS NULL OR runtime_kind = $4)
              AND ($5::text IS NULL OR status = $5)
              AND (NOT $6 OR status = 'published')
            ORDER BY CASE WHEN project_id = $1 THEN 0 WHEN project_id IS NULL THEN 1 ELSE 2 END ASC,
                     is_builtin DESC, usage_count DESC, key ASC
            "#
        );
        let rows = client
            .query(
                &sql,
                &[
                    &filter.project_id,
                    &q_like,
                    &cat,
                    &rt,
                    &st,
                    &filter.published_only,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ToolHubToolRow::from_row).collect())
    }

    pub async fn get_by_id(&self, id: Uuid) -> Result<Option<ToolHubToolRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!("SELECT {TOOL_COLS} FROM toolhub_tools WHERE id = $1");
        let row = client
            .query_opt(&sql, &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ToolHubToolRow::from_row))
    }

    /// 按 key 查找项目可见工具（优先匹配当前项目私有定义，其次全局内置，再次跨项目共享）。
    pub async fn get_by_key(
        &self,
        project_id: Option<Uuid>,
        key: &str,
    ) -> Result<Option<ToolHubToolRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            r#"
            SELECT {TOOL_COLS}
            FROM toolhub_tools
            WHERE key = $2 AND (project_id = $1 OR project_id IS NULL OR shared = TRUE)
            ORDER BY CASE WHEN project_id = $1 THEN 0 WHEN project_id IS NULL THEN 1 ELSE 2 END ASC
            LIMIT 1
            "#
        );
        let row = client
            .query_opt(&sql, &[&project_id, &key])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(ToolHubToolRow::from_row))
    }

    pub async fn list_versions(
        &self,
        tool_id: Uuid,
    ) -> Result<Vec<ToolHubVersionRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, tool_id, version, spec_json, artifact_uri, artifact_sha256,
                       test_report, changelog, source_run_id, published_by, created_at
                FROM toolhub_versions
                WHERE tool_id = $1
                ORDER BY created_at DESC
                "#,
                &[&tool_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(ToolHubVersionRow::from_row).collect())
    }

    /// 将指定版本（缺省为最新版本）切换为已发布生效态（同时支撑发布与回滚）。
    pub async fn activate_version(
        &self,
        tool_id: Uuid,
        target_version: Option<&str>,
    ) -> Result<ToolHubToolRow, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let ver_row = if let Some(v) = target_version.map(str::trim).filter(|s| !s.is_empty()) {
            tx.query_opt(
                "SELECT version, spec_json FROM toolhub_versions WHERE tool_id = $1 AND version = $2",
                &[&tool_id, &v],
            )
            .await
        } else {
            tx.query_opt(
                "SELECT version, spec_json FROM toolhub_versions WHERE tool_id = $1 ORDER BY created_at DESC LIMIT 1",
                &[&tool_id],
            )
            .await
        }
        .map_err(|e| StorageError::Backend(e.to_string()))?
        .ok_or_else(|| StorageError::NotFound("目标工具版本不存在".to_string()))?;

        let version: String = ver_row.get("version");
        let mut spec_json: Value = ver_row.get("spec_json");
        if let Some(obj) = spec_json.as_object_mut() {
            obj.insert("status".to_string(), serde_json::json!("published"));
        }

        let sql = format!(
            r#"
            UPDATE toolhub_tools
            SET status = 'published',
                published_version = $2,
                spec_json = $3,
                updated_at = NOW()
            WHERE id = $1
            RETURNING {TOOL_COLS}
            "#
        );
        let row = tx
            .query_one(&sql, &[&tool_id, &version, &spec_json])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ToolHubToolRow::from_row(&row))
    }

    pub async fn deprecate_tool(&self, tool_id: Uuid) -> Result<ToolHubToolRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let sql = format!(
            "UPDATE toolhub_tools SET status = 'deprecated', updated_at = NOW() WHERE id = $1 RETURNING {TOOL_COLS}"
        );
        let row = client
            .query_opt(&sql, &[&tool_id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("ToolHub 工具不存在".to_string()))?;
        Ok(ToolHubToolRow::from_row(&row))
    }
}
