#![deny(warnings)]
//! `flow-engine` —— `ZhuYe-Flow` 持久化 DAG 调度引擎（L4）。
//!
//! 职责边界：仅通过 `flow-storage`（PostgreSQL）与 Worker 协调状态，
//! 严禁反向依赖 `flow-api` 或发起任何 HTTP 控制面回调。

pub mod capability_forge;
pub mod git_prep;
pub mod interaction;
pub mod manager_actions;
pub mod manager_agent;
pub mod manager_helpers;
pub mod node_exec;
mod node_exec_interact;
pub mod phase_watchdog;
pub mod preview_archive;
pub mod reconcile;
pub mod report_cache;
pub mod resume;
pub mod retry_policy;
pub mod rework;
pub mod roadmap_ops;
pub mod sandbox;
pub mod sandbox_admission;
pub mod sandbox_console;
pub mod sandbox_console_sessions;
pub mod sandbox_docker_fallback;
pub mod sandbox_docker_spec;
pub mod sandbox_driver;
pub mod sandbox_egress;
pub mod sandbox_gvisor;
pub mod sandbox_pool;
pub mod sandbox_reclaim;
pub mod sandbox_reconcile;
pub mod sandbox_runtime;
pub mod sandbox_tiered;
pub mod scheduler;
mod scheduler_batch;
pub mod secret_policy;
pub mod state;
pub mod step;
pub mod subflow;
pub mod subflow_dispatch;
mod subflow_helpers;
mod toolhub_metrics_hook;
pub mod toolhub_publish;
pub mod workspace_fs;
pub mod workspace_git;
pub mod workspace_ops;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use flow_domain::CredentialVault;
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{CredentialScope, RunStatus, TokenUsage, WorkflowSnapshot};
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
    ///
    /// 冻结与目录装配的唯一实现在 `flow_storage::run_launch`；此处仅按键寻址。
    pub async fn freeze_snapshot(
        &self,
        project_id: Option<Uuid>,
        workflow_key: &str,
    ) -> Result<(Uuid, i32, WorkflowSnapshot), EngineError> {
        let wf = self
            .storage
            .workflows()
            .get_by_key(project_id, workflow_key)
            .await?
            .ok_or_else(|| EngineError::Domain(format!("找不到工作流 `{workflow_key}`")))?;
        let snapshot = flow_storage::run_launch::freeze_snapshot(&self.storage, &wf)
            .await
            .map_err(EngineError::from)?;
        let rev = wf.published_revision.unwrap_or(wf.current_revision);
        Ok((wf.id, rev, snapshot))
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

    pub(crate) async fn resolve_secret_policies(
        &self,
        run: &RunRow,
    ) -> BTreeMap<String, secret_policy::SecretNodePolicy> {
        let mut policies = BTreeMap::new();
        let Ok(rows) = self
            .storage
            .credentials()
            .resolve_run_secrets(run.triggered_by, run.project_id)
            .await
        else {
            return policies;
        };
        for row in rows {
            if !row.allowed_node_kinds.is_empty()
                || !row.allowed_executors.is_empty()
                || !row.sensitive_output_fields.is_empty()
            {
                policies.insert(
                    row.name,
                    secret_policy::SecretNodePolicy {
                        allowed_node_kinds: row.allowed_node_kinds,
                        allowed_executors: row.allowed_executors,
                        sensitive_output_fields: row.sensitive_output_fields,
                    },
                );
            }
        }
        policies
    }

    /// 按优先级（平台共享 -> 项目共享 -> 个人覆盖）解析并解密当前 Run 可见的执行器模型端点配置。
    pub(crate) async fn resolve_executor_configs(
        &self,
        run: &RunRow,
    ) -> BTreeMap<String, ResolvedExecutorConfig> {
        let mut map = BTreeMap::new();
        let Ok(rows) = self
            .storage
            .executor_configs()
            .resolve_effective_for_run(run.triggered_by, run.project_id)
            .await
        else {
            return map;
        };
        for row in rows {
            let api_key = match (&self.config.vault, &row.encrypted_api_key) {
                (Some(vault), Some(enc)) => {
                    let scope = match row.scope.as_str() {
                        "user_personal" => CredentialScope::UserPersonal,
                        "project_shared" => CredentialScope::ProjectShared,
                        "platform_shared" => CredentialScope::PlatformShared,
                        _ => continue,
                    };
                    vault
                        .decrypt(row.id, scope, row.key_version, enc)
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                        .filter(|s| !s.trim().is_empty())
                }
                _ => None,
            };
            map.insert(
                row.executor_id.to_ascii_lowercase(),
                ResolvedExecutorConfig {
                    api_protocol: row.api_protocol,
                    base_url: row.base_url,
                    api_key,
                    default_model: row.default_model,
                },
            );
        }
        map
    }
}

/// 已按三级优先级合并并解密的执行器模型端点配置。
#[derive(Debug, Clone)]
pub(crate) struct ResolvedExecutorConfig {
    pub api_protocol: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub default_model: String,
}
