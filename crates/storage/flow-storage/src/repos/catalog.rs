//! 可复用资产目录仓储：Agent Role、Skill 与 MCP Server。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_protocol::{AgentRoleSpec, McpServerSpec, SkillSpec};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;

/// Agent Role 数据库行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRoleRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub default_harness: Option<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
    pub spec_json: serde_json::Value,
    pub revision: i32,
    pub is_builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AgentRoleRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            description: r.get("description"),
            default_harness: r.get("default_harness"),
            default_model: r.get("default_model"),
            default_effort: r.get("default_effort"),
            spec_json: r.get("spec_json"),
            revision: r.get("revision"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// Skill 数据库行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub content: String,
    pub files_json: serde_json::Value,
    pub is_builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// MCP Server 数据库行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub spec_json: serde_json::Value,
    pub is_builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 资产目录仓储。
#[derive(Clone)]
pub struct CatalogRepo {
    pool: Pool,
}

impl CatalogRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }

    pub async fn upsert_role(
        &self,
        project_id: Option<Uuid>,
        spec: &AgentRoleSpec,
        is_builtin: bool,
    ) -> Result<AgentRoleRow, StorageError> {
        let id = Uuid::new_v4();
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_one(
                r#"
                INSERT INTO agent_roles (
                    id, project_id, key, name, description, default_harness, default_model, default_effort, spec_json, is_builtin
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET
                    name = EXCLUDED.name,
                    description = EXCLUDED.description,
                    default_harness = EXCLUDED.default_harness,
                    default_model = EXCLUDED.default_model,
                    default_effort = EXCLUDED.default_effort,
                    spec_json = EXCLUDED.spec_json,
                    revision = agent_roles.revision + 1,
                    updated_at = NOW()
                RETURNING id, project_id, key, name, description, default_harness, default_model, default_effort, spec_json, revision, is_builtin, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &spec.key,
                    &spec.name,
                    &spec.description,
                    &spec.default_harness,
                    &spec.default_model,
                    &spec.default_effort,
                    &spec_json,
                    &is_builtin,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(AgentRoleRow::from_row(&row))
    }

    pub async fn list_roles(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<AgentRoleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        // 排序确保共享/全局在先、当前项目私有在后，使 BTreeMap 装配时项目级同名角色稳定覆写全局/共享角色。
        let rows = client
            .query(
                r#"
                SELECT id, project_id, key, name, description, default_harness, default_model, default_effort, spec_json, revision, is_builtin, created_at, updated_at
                FROM agent_roles
                WHERE project_id IS NULL OR project_id = $1 OR shared = TRUE
                ORDER BY CASE WHEN project_id = $1 THEN 2 WHEN project_id IS NULL THEN 1 ELSE 0 END ASC,
                         is_builtin DESC, key ASC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(AgentRoleRow::from_row).collect())
    }

    pub async fn upsert_skill(
        &self,
        project_id: Option<Uuid>,
        spec: &SkillSpec,
        is_builtin: bool,
    ) -> Result<SkillRow, StorageError> {
        let id = Uuid::new_v4();
        let files_json =
            serde_json::to_value(&spec.files).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO skills (id, project_id, key, name, content, files_json, is_builtin)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET
                    name = EXCLUDED.name,
                    content = EXCLUDED.content,
                    files_json = CASE WHEN jsonb_typeof(EXCLUDED.files_json) = 'object' AND EXCLUDED.files_json <> '{}'::jsonb THEN EXCLUDED.files_json ELSE skills.files_json END,
                    updated_at = NOW()
                RETURNING id, project_id, key, name, content, files_json, is_builtin, created_at, updated_at
                "#,
                &[&id, &project_id, &spec.key, &spec.name, &spec.content, &files_json, &is_builtin],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(SkillRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            content: r.get("content"),
            files_json: r.get("files_json"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_skills(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<SkillRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, key, name, content, files_json, is_builtin, created_at, updated_at \
                 FROM skills \
                 WHERE project_id IS NULL OR project_id = $1 OR shared = TRUE \
                 ORDER BY CASE WHEN project_id = $1 THEN 2 WHEN project_id IS NULL THEN 1 ELSE 0 END ASC, key ASC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| SkillRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                key: r.get("key"),
                name: r.get("name"),
                content: r.get("content"),
                files_json: r.get("files_json"),
                is_builtin: r.get("is_builtin"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn upsert_mcp(
        &self,
        project_id: Option<Uuid>,
        spec: &McpServerSpec,
        is_builtin: bool,
    ) -> Result<McpServerRow, StorageError> {
        let id = Uuid::new_v4();
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO mcp_servers (id, project_id, key, name, spec_json, is_builtin)
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET name = EXCLUDED.name, spec_json = EXCLUDED.spec_json, updated_at = NOW()
                RETURNING id, project_id, key, name, spec_json, is_builtin, created_at, updated_at
                "#,
                &[&id, &project_id, &spec.key, &spec.name, &spec_json, &is_builtin],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(McpServerRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            spec_json: r.get("spec_json"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
    }

    pub async fn list_mcps(
        &self,
        project_id: Option<Uuid>,
    ) -> Result<Vec<McpServerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, project_id, key, name, spec_json, is_builtin, created_at, updated_at \
                 FROM mcp_servers \
                 WHERE project_id IS NULL OR project_id = $1 OR shared = TRUE \
                 ORDER BY CASE WHEN project_id = $1 THEN 2 WHEN project_id IS NULL THEN 1 ELSE 0 END ASC, key ASC",
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| McpServerRow {
                id: r.get("id"),
                project_id: r.get("project_id"),
                key: r.get("key"),
                name: r.get("name"),
                spec_json: r.get("spec_json"),
                is_builtin: r.get("is_builtin"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    /// 按主键精确读取 Agent 角色（供删改与修订鉴权前核对归属）。
    pub async fn get_role_by_id(&self, id: Uuid) -> Result<Option<AgentRoleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, key, name, description, default_harness, default_model, default_effort, spec_json, revision, is_builtin, created_at, updated_at FROM agent_roles WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(AgentRoleRow::from_row))
    }

    /// 按主键精确读取技能资产（供删改鉴权前核对归属）。
    pub async fn get_skill_by_id(&self, id: Uuid) -> Result<Option<SkillRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, key, name, content, files_json, is_builtin, created_at, updated_at FROM skills WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| SkillRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            content: r.get("content"),
            files_json: r.get("files_json"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }))
    }

    /// 按主键精确读取 MCP Server 资产（供删改与探针鉴权前核对归属）。
    pub async fn get_mcp_by_id(&self, id: Uuid) -> Result<Option<McpServerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, key, name, spec_json, is_builtin, created_at, updated_at FROM mcp_servers WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| McpServerRow {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            spec_json: r.get("spec_json"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }))
    }
}
