//! 工程规则资产目录、资产安全删除、角色版本与多文件技能扩展仓储。

use chrono::{DateTime, Utc};
use flow_protocol::{AgentRoleSpec, RuleSpec};
use serde::{Deserialize, Serialize};
use tokio_postgres::Row;
use uuid::Uuid;

use crate::StorageError;
use crate::repos::catalog::{AgentRoleRow, CatalogRepo};

/// 工程规则数据库行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleRow {
    pub id: Uuid,
    pub project_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: String,
    pub content: String,
    pub priority: i32,
    pub shared: bool,
    pub is_builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RuleRow {
    fn from_row(r: &Row) -> Self {
        Self {
            id: r.get("id"),
            project_id: r.get("project_id"),
            key: r.get("key"),
            name: r.get("name"),
            description: r.get("description"),
            content: r.get("content"),
            priority: r.get("priority"),
            shared: r.get("shared"),
            is_builtin: r.get("is_builtin"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }
    }
}

/// 角色版本快照行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleRevisionRow {
    pub id: Uuid,
    pub role_id: Uuid,
    pub revision: i32,
    pub spec_json: serde_json::Value,
    pub summary: String,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

impl CatalogRepo {
    /// 新增或更新规则资产。
    pub async fn upsert_rule(
        &self,
        project_id: Option<Uuid>,
        spec: &RuleSpec,
        is_builtin: bool,
    ) -> Result<RuleRow, StorageError> {
        let id = Uuid::new_v4();
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let r = client
            .query_one(
                r#"
                INSERT INTO catalog_rules (id, project_id, key, name, description, content, priority, shared, is_builtin)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT (COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
                DO UPDATE SET
                    name = EXCLUDED.name,
                    description = EXCLUDED.description,
                    content = EXCLUDED.content,
                    priority = EXCLUDED.priority,
                    shared = EXCLUDED.shared,
                    updated_at = NOW()
                RETURNING id, project_id, key, name, description, content, priority, shared, is_builtin, created_at, updated_at
                "#,
                &[
                    &id,
                    &project_id,
                    &spec.key.trim(),
                    &spec.name.trim(),
                    &spec.description,
                    &spec.content,
                    &spec.priority,
                    &spec.shared,
                    &is_builtin,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(RuleRow::from_row(&r))
    }

    /// 列出当前项目及共享作用域可见的全部规则资产（项目级排后确保同名覆写全局/共享）。
    pub async fn list_rules(&self, project_id: Option<Uuid>) -> Result<Vec<RuleRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, key, name, description, content, priority, shared, is_builtin, created_at, updated_at
                FROM catalog_rules
                WHERE project_id IS NULL OR project_id = $1 OR shared = TRUE
                ORDER BY CASE WHEN project_id = $1 THEN 2 WHEN project_id IS NULL THEN 1 ELSE 0 END ASC,
                         priority DESC, key ASC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(RuleRow::from_row).collect())
    }

    /// 按主键精确读取规则资产（供删除鉴权前核对项目归属）。
    pub async fn get_rule_by_id(&self, id: Uuid) -> Result<Option<RuleRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT id, project_id, key, name, description, content, priority, shared, is_builtin, created_at, updated_at FROM catalog_rules WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.as_ref().map(RuleRow::from_row))
    }

    /// 安全删除规则资产（若同作用域/共享下游角色仍在引用则拒绝）。
    pub async fn delete_rule(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT key, project_id, shared FROM catalog_rules WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("规则不存在".to_string()))?;
        let key: String = row.get("key");
        let project_id: Option<Uuid> = row.get("project_id");
        let shared: bool = row.get("shared");
        let in_use: bool = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM agent_roles WHERE spec_json->'rules' ? $1 \
                 AND ($2::uuid IS NULL OR $3 = TRUE OR project_id = $2))",
                &[&key, &project_id, &shared],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if in_use {
            return Err(StorageError::Conflict(format!(
                "规则 `{key}` 仍被现有角色引用，请先解绑后再删除"
            )));
        }
        client
            .execute("DELETE FROM catalog_rules WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 安全删除技能资产（仍被同作用域/共享下游角色引用时返回冲突）。
    pub async fn delete_skill(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT key, project_id, shared FROM skills WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("技能不存在".to_string()))?;
        let key: String = row.get("key");
        let project_id: Option<Uuid> = row.get("project_id");
        let shared: bool = row.get("shared");
        let in_use: bool = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM agent_roles WHERE spec_json->'skills' ? $1 \
                 AND ($2::uuid IS NULL OR $3 = TRUE OR project_id = $2))",
                &[&key, &project_id, &shared],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if in_use {
            return Err(StorageError::Conflict(format!(
                "技能 `{key}` 仍被现有角色引用，请先解绑后再删除"
            )));
        }
        client
            .execute("DELETE FROM skills WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 安全删除 MCP Server（仍被同作用域/共享下游角色引用时返回冲突）。
    pub async fn delete_mcp(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT key, project_id, shared FROM mcp_servers WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("MCP 服务不存在".to_string()))?;
        let key: String = row.get("key");
        let project_id: Option<Uuid> = row.get("project_id");
        let shared: bool = row.get("shared");
        let in_use: bool = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM agent_roles WHERE spec_json->'mcp_servers' ? $1 \
                 AND ($2::uuid IS NULL OR $3 = TRUE OR project_id = $2))",
                &[&key, &project_id, &shared],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if in_use {
            return Err(StorageError::Conflict(format!(
                "MCP 服务 `{key}` 仍被现有角色引用，请先解绑后再删除"
            )));
        }
        client
            .execute("DELETE FROM mcp_servers WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 安全删除 Agent 角色（内置角色与被工作流引用的角色不可删；转义 SQL LIKE 通配符并限定作用域）。
    pub async fn delete_role(&self, id: Uuid) -> Result<(), StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT key, project_id, shared, is_builtin FROM agent_roles WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("角色不存在".to_string()))?;
        let key: String = row.get("key");
        let project_id: Option<Uuid> = row.get("project_id");
        let shared: bool = row.get("shared");
        let is_builtin: bool = row.get("is_builtin");
        if is_builtin {
            return Err(StorageError::Conflict("内置只读角色不允许删除".to_string()));
        }
        // 对 LIKE 通配符做显式转义，防止含 `_` 或 `%` 的角色键名误命中其他工作流。
        let escaped_key = key
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%\"role_ref\":\"{escaped_key}\"%");
        let pattern_spaced = format!("%\"role_ref\": \"{escaped_key}\"%");
        let in_use: bool = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM workflows \
                 WHERE (resolved_ir::text LIKE $1 ESCAPE '\\' OR resolved_ir::text LIKE $2 ESCAPE '\\') \
                   AND ($3::uuid IS NULL OR $4 = TRUE OR project_id = $3))",
                &[&pattern, &pattern_spaced, &project_id, &shared],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if in_use {
            return Err(StorageError::Conflict(format!(
                "角色 `{key}` 仍被工作流引用，请先移除节点引用后再删除"
            )));
        }
        client
            .execute("DELETE FROM agent_roles WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 记录一次角色版本快照。
    pub async fn record_role_revision(
        &self,
        role_id: Uuid,
        revision: i32,
        spec: &AgentRoleSpec,
        summary: &str,
        created_by: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let rev_id = Uuid::new_v4();
        let spec_json =
            serde_json::to_value(spec).map_err(|e| StorageError::Backend(e.to_string()))?;
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO agent_role_revisions (id, role_id, revision, spec_json, summary, created_by)
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (role_id, revision) DO NOTHING
                "#,
                &[&rev_id, &role_id, &revision, &spec_json, &summary, &created_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 查询角色历史修订列表。
    pub async fn list_role_revisions(
        &self,
        role_id: Uuid,
    ) -> Result<Vec<RoleRevisionRow>, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                "SELECT id, role_id, revision, spec_json, summary, created_by, created_at FROM agent_role_revisions WHERE role_id = $1 ORDER BY revision DESC",
                &[&role_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|r| RoleRevisionRow {
                id: r.get("id"),
                role_id: r.get("role_id"),
                revision: r.get("revision"),
                spec_json: r.get("spec_json"),
                summary: r.get("summary"),
                created_by: r.get("created_by"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// 恢复角色至指定历史版本（并产生新版本号）。
    pub async fn restore_role_revision(
        &self,
        role_id: Uuid,
        revision: i32,
        actor: Option<Uuid>,
    ) -> Result<AgentRoleRow, StorageError> {
        let client = self
            .pool()
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rev_row = client
            .query_opt(
                "SELECT spec_json FROM agent_role_revisions WHERE role_id = $1 AND revision = $2",
                &[&role_id, &revision],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("目标角色修订版本不存在".to_string()))?;
        let spec_json: serde_json::Value = rev_row.get("spec_json");
        let spec: AgentRoleSpec = serde_json::from_value(spec_json)
            .map_err(|e| StorageError::Backend(format!("角色快照解析失败: {e}")))?;

        let cur = client
            .query_opt(
                "SELECT project_id, is_builtin FROM agent_roles WHERE id = $1",
                &[&role_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .ok_or_else(|| StorageError::NotFound("角色不存在".to_string()))?;
        let project_id: Option<Uuid> = cur.get("project_id");
        let is_builtin: bool = cur.get("is_builtin");
        let updated = self.upsert_role(project_id, &spec, is_builtin).await?;
        let _ = self
            .record_role_revision(
                updated.id,
                updated.revision,
                &spec,
                &format!("从修订 v{revision} 恢复"),
                actor,
            )
            .await;
        Ok(updated)
    }
}
