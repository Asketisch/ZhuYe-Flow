#![deny(warnings)]
//! `flow-engine` —— `ZhuYe-Flow` 持久化 DAG 调度引擎（L4）。
//!
//! 职责边界：仅通过 `flow-storage`（PostgreSQL）与 Worker 协调状态，
//! 严禁反向依赖 `flow-api` 或发起任何 HTTP 控制面回调。

pub mod git_prep;
pub mod node_exec;
pub mod preview_archive;
pub mod resume;
pub mod rework;
pub mod sandbox;
pub mod sandbox_driver;
pub mod sandbox_reconcile;
pub mod scheduler;
pub mod state;
pub mod step;
pub mod subflow;
pub mod workspace_fs;
pub mod workspace_git;
pub mod workspace_ops;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use flow_domain::CredentialVault;
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{
    CredentialScope, RuleSpec, RunStatus, SkillSpec, TokenUsage, WorkflowIr, WorkflowSnapshot,
    WorkflowTomlDocument,
};
use flow_storage::{PgStorage, RunRow, StorageError};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// 调度引擎错误类型。
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("工作流快照解析失败: {0}")]
    InvalidSnapshot(String),
    #[error("存储层错误: {0}")]
    Storage(#[from] StorageError),
    #[error("领域规则校验失败: {0}")]
    Domain(String),
    #[error("节点执行异常: {0}")]
    Execution(String),
    #[error("子工作流嵌套超过最大深度限制")]
    MaxSubflowDepth,
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
}

/// 调度执行参数配置。
#[derive(Clone)]
pub struct EngineConfig {
    /// 当前 Worker 实例标识（用于 Lease 围栏校验）。
    pub worker_id: String,
    /// Run 隔离工作区根目录。
    pub workspace_base: PathBuf,
    /// 可选凭据保险箱（用于运行期解密项目/个人/平台密钥注入节点 `env`）。
    pub vault: Option<CredentialVault>,
    /// 单 Run 内最大并行节点数。
    pub max_parallel_nodes: usize,
    /// Harness 注册中心。
    pub harnesses: Arc<HarnessRegistry>,
    /// Node 执行器注册中心。
    pub nodes: Arc<NodeRegistry>,
}

/// 单次 `execute_run` 调度返回摘要。
#[derive(Debug, Clone)]
pub struct EngineOutcome {
    /// Run 最终状态或挂起状态（`WaitingApproval` / `Paused` / 终态）。
    pub status: RunStatus,
    /// 累计 Token 与成本消耗。
    pub usage: TokenUsage,
    /// 若失败或被拒，携带简要原因。
    pub error: Option<String>,
}

/// 持久化 DAG 调度器。
#[derive(Clone)]
pub struct WorkflowEngine {
    storage: PgStorage,
    config: EngineConfig,
}

impl WorkflowEngine {
    /// 构造绑定存储与执行配置的调度引擎。
    pub fn new(storage: PgStorage, config: EngineConfig) -> Self {
        Self { storage, config }
    }

    pub fn storage(&self) -> &PgStorage {
        &self.storage
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// 调度执行已认领 Lease 的 Run（支持断点恢复、审批续跑与子工作流嵌套）。
    pub async fn execute_run(
        &self,
        run: &RunRow,
        cancel: CancellationToken,
    ) -> Result<EngineOutcome, EngineError> {
        self.execute_run_with_depth(run, cancel, 0).await
    }

    pub(crate) fn execute_run_with_depth<'a>(
        &'a self,
        run: &'a RunRow,
        cancel: CancellationToken,
        depth: u8,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EngineOutcome, EngineError>> + Send + 'a>,
    > {
        Box::pin(async move {
            if depth > 8 {
                return Err(EngineError::MaxSubflowDepth);
            }

            let snapshot: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
                .map_err(|e| EngineError::InvalidSnapshot(e.to_string()))?;

            let mut run_copy = run.clone();
            let mut decrypted_env = self.resolve_env_secrets(&run_copy).await?;
            let prepared =
                sandbox::prepare_run_sandbox(self, &run_copy, &snapshot, &decrypted_env, &cancel)
                    .await?;
            let workspace_dir = prepared.active.workspace_dir.clone();
            let active_sandbox = prepared.active.clone();

            let res = match git_prep::prepare_run_repository(
                self,
                &mut run_copy,
                &snapshot,
                &mut decrypted_env,
                &workspace_dir,
                &active_sandbox,
                &cancel,
            )
            .await
            {
                Ok(()) => {
                    scheduler::run_scheduler_loop(
                        self,
                        &run_copy,
                        snapshot,
                        decrypted_env,
                        workspace_dir,
                        active_sandbox,
                        cancel,
                        depth,
                    )
                    .await
                }
                Err(err) => Err(err),
            };

            let finalize_status = match &res {
                Ok(outcome) => outcome.status,
                Err(_) => RunStatus::Failed,
            };
            sandbox_reconcile::finalize_run_sandbox(self, &run_copy, &prepared, finalize_status)
                .await;
            res
        })
    }

    /// 冻结指定工作流键的运行期快照（供触发或子工作流调用）。
    pub async fn freeze_snapshot(
        &self,
        project_id: Option<Uuid>,
        workflow_key: &str,
    ) -> Result<(Uuid, i32, WorkflowSnapshot), EngineError> {
        let root_wf = self
            .storage
            .workflows()
            .get_by_key(project_id, workflow_key)
            .await?
            .ok_or_else(|| EngineError::Domain(format!("找不到工作流 `{workflow_key}`")))?;

        let wf_ir: WorkflowIr = if !root_wf.source_toml.trim().is_empty()
            && matches!(
                flow_domain::parse_toml_document(&root_wf.source_toml),
                Ok(WorkflowTomlDocument::Delta(_))
            ) {
            self.resolve_toml_chain_async(project_id, &root_wf.source_toml)
                .await?
        } else {
            serde_json::from_value(root_wf.resolved_ir.clone())
                .map_err(|e| EngineError::InvalidSnapshot(e.to_string()))?
        };

        let catalog = self.storage.catalog();
        let all_roles = catalog.list_roles(project_id).await?;
        let all_skills = catalog.list_skills(project_id).await?;
        let all_mcps = catalog.list_mcps(project_id).await?;
        let all_rules = catalog.list_rules(project_id).await?;

        let mut roles = BTreeMap::new();
        for r in all_roles {
            if let Ok(spec) = serde_json::from_value(r.spec_json) {
                roles.insert(r.key, spec);
            }
        }
        let mut skills = BTreeMap::new();
        for s in all_skills {
            let files: BTreeMap<String, String> =
                serde_json::from_value(s.files_json).unwrap_or_default();
            skills.insert(
                s.key.clone(),
                SkillSpec {
                    key: s.key,
                    name: s.name,
                    content: s.content,
                    files,
                },
            );
        }
        let mut mcp_servers = BTreeMap::new();
        for m in all_mcps {
            if let Ok(spec) = serde_json::from_value(m.spec_json) {
                mcp_servers.insert(m.key, spec);
            }
        }
        let mut rules = BTreeMap::new();
        for rl in all_rules {
            rules.insert(
                rl.key.clone(),
                RuleSpec {
                    key: rl.key,
                    name: rl.name,
                    description: rl.description,
                    content: rl.content,
                    priority: rl.priority,
                    shared: rl.shared,
                },
            );
        }

        let snapshot = WorkflowSnapshot {
            workflow: wf_ir,
            roles,
            skills,
            mcp_servers,
            rules,
            frozen_at: chrono::Utc::now(),
        };
        let rev = root_wf
            .published_revision
            .unwrap_or(root_wf.current_revision);
        Ok((root_wf.id, rev, snapshot))
    }

    async fn resolve_toml_chain_async(
        &self,
        project_id: Option<Uuid>,
        root_toml: &str,
    ) -> Result<WorkflowIr, EngineError> {
        let mut deltas = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut cur_doc = flow_domain::parse_toml_document(root_toml)
            .map_err(|e| EngineError::Domain(e.to_string()))?;

        let mut base_ir = loop {
            match cur_doc {
                WorkflowTomlDocument::Full(ir) => break ir,
                WorkflowTomlDocument::Delta(delta) => {
                    if !seen.insert(delta.extends.clone()) {
                        return Err(EngineError::Domain(format!(
                            "检测到工作流循环继承: {}",
                            delta.extends
                        )));
                    }
                    let parent_row = self
                        .storage
                        .workflows()
                        .get_by_key(project_id, &delta.extends)
                        .await?
                        .ok_or_else(|| {
                            EngineError::Domain(format!("缺失父蓝图 `{}`", delta.extends))
                        })?;
                    let parent_key = delta.extends.clone();
                    deltas.push(delta);
                    if !parent_row.source_toml.trim().is_empty() {
                        cur_doc = flow_domain::parse_toml_document(&parent_row.source_toml)
                            .map_err(|e| EngineError::Domain(e.to_string()))?;
                    } else {
                        let parent_ir: WorkflowIr = serde_json::from_value(parent_row.resolved_ir)
                            .map_err(|e| {
                                EngineError::Domain(format!(
                                    "父蓝图 `{parent_key}` IR 反序列化失败: {e}"
                                ))
                            })?;
                        break parent_ir;
                    }
                }
            }
        };

        for delta in deltas.into_iter().rev() {
            base_ir = flow_domain::merge_workflow_inheritance(&base_ir, &delta);
        }
        Ok(base_ir)
    }

    pub(crate) async fn resolve_env_secrets(
        &self,
        run: &RunRow,
    ) -> Result<BTreeMap<String, String>, EngineError> {
        let mut env = BTreeMap::new();
        let Some(vault) = &self.config.vault else {
            return Ok(env);
        };
        let rows = self
            .storage
            .credentials()
            .resolve_run_secrets(run.triggered_by, run.project_id)
            .await?;
        for row in rows {
            let scope = match row.scope.as_str() {
                "user_personal" => CredentialScope::UserPersonal,
                "project_shared" => CredentialScope::ProjectShared,
                "platform_shared" => CredentialScope::PlatformShared,
                _ => continue,
            };
            if let Ok(bytes) = vault.decrypt(row.id, scope, row.key_version, &row.encrypted_payload)
                && let Ok(secret) = String::from_utf8(bytes)
            {
                env.insert(row.name, secret);
            }
        }
        Ok(env)
    }
}
