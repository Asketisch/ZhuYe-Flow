#![deny(warnings)]
//! 项目级 ToolHub 治理策略仓储扩展（从 `repos/toolhub.rs` 拆分以维持单文件行数上限）。

use flow_protocol::ToolHubGovernancePolicy;
use uuid::Uuid;

use super::ToolHubRepo;
use crate::StorageError;

impl ToolHubRepo {
    /// 读取项目 ToolHub 治理策略（无配置行时返回安全默认值）。
    pub async fn get_policy(
        &self,
        project_id: Uuid,
    ) -> Result<ToolHubGovernancePolicy, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT auto_publish_on_green, require_plan_approval, allow_wasm,
                       allow_network_tools, default_forge_workflow_key
                FROM toolhub_policies WHERE project_id = $1
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(match row {
            Some(r) => ToolHubGovernancePolicy {
                auto_publish_on_green: r.get("auto_publish_on_green"),
                require_plan_approval: r.get("require_plan_approval"),
                allow_wasm: r.get("allow_wasm"),
                allow_network_tools: r.get("allow_network_tools"),
                default_forge_workflow_key: r.get("default_forge_workflow_key"),
            },
            None => ToolHubGovernancePolicy::default(),
        })
    }

    /// 写入或更新项目 ToolHub 治理策略。
    pub async fn upsert_policy(
        &self,
        project_id: Uuid,
        policy: &ToolHubGovernancePolicy,
    ) -> Result<ToolHubGovernancePolicy, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let wf_key = if policy.default_forge_workflow_key.trim().is_empty() {
            "builtin-tool-forge"
        } else {
            policy.default_forge_workflow_key.trim()
        };
        client
            .execute(
                r#"
                INSERT INTO toolhub_policies (
                    project_id, auto_publish_on_green, require_plan_approval,
                    allow_wasm, allow_network_tools, default_forge_workflow_key
                ) VALUES ($1,$2,$3,$4,$5,$6)
                ON CONFLICT (project_id)
                DO UPDATE SET
                    auto_publish_on_green = EXCLUDED.auto_publish_on_green,
                    require_plan_approval = EXCLUDED.require_plan_approval,
                    allow_wasm = EXCLUDED.allow_wasm,
                    allow_network_tools = EXCLUDED.allow_network_tools,
                    default_forge_workflow_key = EXCLUDED.default_forge_workflow_key,
                    updated_at = NOW()
                "#,
                &[
                    &project_id,
                    &policy.auto_publish_on_green,
                    &policy.require_plan_approval,
                    &policy.allow_wasm,
                    &policy.allow_network_tools,
                    &wf_key,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        self.get_policy(project_id).await
    }

    /// 累加工具调用计数与成功计数。
    pub async fn record_invocation(
        &self,
        tool_id: Uuid,
        succeeded: bool,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let inc_ok: i64 = if succeeded { 1 } else { 0 };
        client
            .execute(
                "UPDATE toolhub_tools SET usage_count = usage_count + 1, success_count = success_count + $2 WHERE id = $1",
                &[&tool_id, &inc_ok],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }
}
