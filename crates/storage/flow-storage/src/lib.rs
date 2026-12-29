//! `flow-storage` —— `ZhuYe-Flow` 持久层与事件总线实现（L2）。
//!
//! 基于 `tokio-postgres` + `deadpool-postgres` 按业务领域拆分仓储，确保控制面
//! （`flow-api`）与执行面（`flow-worker`）共享同一份数据真源，严禁反向 HTTP 回调。

#![deny(warnings)]

pub mod blob_store;
pub mod blob_store_s3;
pub mod event_bus;
mod event_bus_hub;
mod migrations;
pub mod repos;
pub mod run_launch;
pub mod schema_compat;

use std::path::PathBuf;
use std::str::FromStr;

use async_trait::async_trait;
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use flow_protocol::FlowEvent;
use thiserror::Error;
use tokio_postgres::NoTls;
use uuid::Uuid;

pub use blob_store::LocalFsBlobStore;
pub use blob_store_s3::{ReservedS3BlobStore, S3CompatibleConfig};
pub use event_bus::{
    CONSOLE_IO_CHANNEL, NODE_STEER_CHANNEL, PgEventBus, RUN_QUEUED_CHANNEL, SANDBOX_OPS_CHANNEL,
    WORKSPACE_OPS_CHANNEL, WORKSPACE_OPS_DONE_CHANNEL,
};
use migrations::MIGRATIONS;
pub use repos::{
    ActivityRefsRepo, AgentRoleRow, AgentRuntimeProfileRow, AnalyticsRepo, ApiTokenRow,
    ApplyJumpParams, ApprovalRow, ApprovalsRepo, ArtifactRow, ArtifactsRepo,
    AssistantGenerationRow, AssistantMessageRow, AssistantRepo, AssistantSessionRow, AuditLogRow,
    BusinessDomainRow, CapabilityRequestRow, CapabilityRequestsRepo, CatalogRepo, ClaimDecisionRow,
    ClaimEvoRepo, CompleteDecisionParams, ConcurrencyLimitRow, ConcurrencyTimersRepo,
    CredentialSecretRow, CredentialSummaryRow, CredentialsRepo, DebugPinsRepo, DecideTriageParams,
    DomainAssignmentRow, EntityActivityRow, EntityReferenceRow, EvalEvolutionRepo, EvoReplayRow,
    EvolutionFindingRow, EvolutionProposalRow, ExecutionTimerRow, ExecutorConfigsRepo,
    ExecutorModelConfigSecretRow, GovernanceRepo, HandoffJobsRepo, HostTrustRow,
    IssueAttachmentRow, IssueCommentRow, IssueCycleRow, IssueHandoffRuleRow, IssueModuleRow,
    IssueRelationRow, IssueRow, IssueViewRow, IssueWakeupRow, IssuesRepo, KnowledgeConnectorRow,
    KnowledgeRepo, KnowledgeUsageRow, LocalKnowledgeHit, ManagerInterventionRow,
    ManagerInterventionsRepo, McpClaimResult, McpGatewayEventRow, McpReceiptRow, McpReceiptsRepo,
    McpServerRow, MrDeliveryRow, NewCapabilityRequestParams, NewInterventionParams,
    NewSandboxParams, NewSubflowInvocationParams, NewThreadedCommentParams, NewTriageIssueParams,
    NodeRunRow, NodeSteersRepo, NotificationBotRow, NotificationDeliveryRow, NotificationsRepo,
    OpsRepo, PmHandoffRepo, PmViewsRepo, PreviewsMrsRepo, PricingRepo, ProjectJoinRequestRow,
    ProjectMemberRow, ProjectRow, ProjectsRepo, RecordToolInvocationParams, RepositoriesRepo,
    RepositoryRow, RoleRevisionRow, RoomMessageRow, RuleRow, RunCheckpointRow, RunControlFlags,
    RunEvaluationRow, RunEventRow, RunPreviewRow, RunRow, RunnerBindCodeRow, RunnerRow,
    RunnerTaskRow, RunnersRepo, RunsRepo, RuntimeProfilesRepo, SandboxConsoleFrameRow,
    SandboxConsoleRepo, SandboxConsoleSessionRow, SandboxEventRow, SandboxEventsRepo,
    SandboxProfileRow, SandboxProfilesRepo, SandboxRow, SandboxRuntimeMeta, SandboxTierCounts,
    SandboxTierStateRow, SandboxesRepo, SandboxesTierRepo, ScheduleExecRow, ScheduleExtRow,
    ScheduleGuardUpdate, SchedulesExtRepo, SharedScheduleTaskRow, SharedScheduleVersionRow,
    SharedSchedulesRepo, SkillRow, SubflowInvocationRow, SubflowInvocationsRepo, TeamRoomRow,
    TokensCredsRepo, ToolHubFailureBrief, ToolHubListFilter, ToolHubMetricsRepo,
    ToolHubMetricsSummary, ToolHubRepo, ToolHubToolRow, ToolHubVersionRow, TriageRepo,
    UpdateSandboxTierParams, UpsertExecutorConfigParams, UpsertToolHubParams, UserGitCredRow,
    UserRow, UsersRepo, WebhookRow, WorkflowPinRow, WorkflowRevisionRow, WorkflowRow,
    WorkflowsRepo, WorkspaceHandoffJobRow, WorkspaceOpRow, WorkspaceOpsRepo,
};
pub use schema_compat::{SchemaCompatReport, evaluate_schema_compat};

/// 存储层统一错误类型。
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("资源不存在: {0}")]
    NotFound(String),
    #[error("并发或唯一性冲突: {0}")]
    Conflict(String),
    #[error("非法输入: {0}")]
    InvalidInput(String),
    #[error("底层存储错误: {0}")]
    Backend(String),
}

/// 数据库连接与产物目录配置。
#[derive(Debug, Clone)]
pub struct StorageConfig {
    /// PostgreSQL 连接串。
    pub database_url: String,
    /// 产物本地共享卷根目录。
    pub artifact_root_dir: PathBuf,
}

/// 跨进程实时事件总线抽象。
#[async_trait]
pub trait EventBus: Send + Sync {
    /// 发布单条标准化工作流事件。
    async fn publish(&self, event: &FlowEvent) -> Result<(), StorageError>;
}

/// 产物二进制存取抽象（首期默认共享文件系统，预留对象存储扩展）。
#[async_trait]
pub trait ArtifactBlobStore: Send + Sync {
    /// 写入产物文件并返回 `(存储 URI, SHA-256 摘要)`。
    async fn put_bytes(
        &self,
        run_id: Uuid,
        relative_path: &str,
        bytes: &[u8],
    ) -> Result<(String, String), StorageError>;

    /// 按存储 URI 读取产物字节。
    ///
    /// URI scheme 属于接口契约的一部分：各后端产出自读的 scheme
    /// （本地实现为 `local://`，对象存储后端如 S3 使用自己的 scheme），
    /// 读方只经本接口访问，不感知具体实现。
    async fn read_uri(&self, storage_uri: &str) -> Result<Vec<u8>, StorageError>;

    /// 若底层为本地文件系统存储，返回根目录路径（供 ToolHub WASM 运行时只读解析 `local://` 产物）。
    fn local_root_dir(&self) -> Option<&std::path::Path> {
        None
    }
}

/// PostgreSQL 存储门面：封装连接池与各领域 Repo 访问入口。
#[derive(Clone)]
pub struct PgStorage {
    pool: Pool,
    database_url: String,
    blob_store: std::sync::Arc<dyn ArtifactBlobStore>,
}

impl std::fmt::Debug for PgStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgStorage")
            .field("database_url", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl PgStorage {
    /// 连接 PostgreSQL 连接池并执行一次探活。
    pub async fn connect(cfg: &StorageConfig) -> Result<Self, StorageError> {
        let pg_cfg = tokio_postgres::Config::from_str(&cfg.database_url)
            .map_err(|e| StorageError::InvalidInput(format!("数据库 URL 非法: {e}")))?;
        let mgr_cfg = ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        };
        let mgr = Manager::from_config(pg_cfg, NoTls, mgr_cfg);
        let pool = Pool::builder(mgr)
            .max_size(24)
            .build()
            .map_err(|e| StorageError::Backend(format!("构建连接池失败: {e}")))?;

        let client = pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(format!("连接 PostgreSQL 失败: {e}")))?;
        client
            .simple_query("SELECT 1")
            .await
            .map_err(|e| StorageError::Backend(format!("数据库探活失败: {e}")))?;

        Ok(Self {
            pool,
            database_url: cfg.database_url.clone(),
            blob_store: std::sync::Arc::new(LocalFsBlobStore::new(&cfg.artifact_root_dir)),
        })
    }

    /// 执行显式 SQL 迁移脚本（使用咨询锁保证多实例安全，不做隐式生产 seed）。
    pub async fn migrate(&self) -> Result<(), StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        client
            .batch_execute(
                "SELECT pg_advisory_lock(78901234);
                 CREATE TABLE IF NOT EXISTS _schema_migrations (
                     version TEXT PRIMARY KEY,
                     applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
                 );",
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;

        let res: Result<(), StorageError> = async {
            for (version, sql) in MIGRATIONS {
                let exists = client
                    .query_opt(
                        "SELECT 1 FROM _schema_migrations WHERE version = $1",
                        &[version],
                    )
                    .await
                    .map_err(|e| StorageError::Backend(e.to_string()))?
                    .is_some();
                if exists {
                    continue;
                }
                let tx = client
                    .transaction()
                    .await
                    .map_err(|e| StorageError::Backend(e.to_string()))?;
                tx.batch_execute(sql)
                    .await
                    .map_err(|e| StorageError::Backend(format!("迁移 {version} 失败: {e}")))?;
                tx.execute(
                    "INSERT INTO _schema_migrations (version) VALUES ($1)",
                    &[version],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
                tx.commit()
                    .await
                    .map_err(|e| StorageError::Backend(e.to_string()))?;
            }
            Ok(())
        }
        .await;

        if let Err(err) = client
            .batch_execute("SELECT pg_advisory_unlock(78901234);")
            .await
        {
            tracing::warn!(error = %err, "释放数据库迁移 advisory lock 失败");
            if res.is_ok() {
                return Err(StorageError::Backend(format!("释放迁移锁失败: {err}")));
            }
        }
        res
    }

    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    pub fn database_url(&self) -> &str {
        &self.database_url
    }

    /// 取产物存储 seam（`Arc<dyn ArtifactBlobStore>`）。
    pub fn blob_store(&self) -> std::sync::Arc<dyn ArtifactBlobStore> {
        self.blob_store.clone()
    }

    pub fn event_bus(&self) -> PgEventBus {
        PgEventBus::new(self.pool.clone(), self.database_url.clone())
    }

    pub fn users(&self) -> UsersRepo {
        UsersRepo::new(self.pool.clone())
    }

    pub fn projects(&self) -> ProjectsRepo {
        ProjectsRepo::new(self.pool.clone())
    }

    pub fn credentials(&self) -> CredentialsRepo {
        CredentialsRepo::new(self.pool.clone())
    }

    pub fn catalog(&self) -> CatalogRepo {
        CatalogRepo::new(self.pool.clone())
    }

    pub fn workflows(&self) -> WorkflowsRepo {
        WorkflowsRepo::new(self.pool.clone())
    }

    pub fn runs(&self) -> RunsRepo {
        RunsRepo::new(self.pool.clone())
    }

    pub fn approvals(&self) -> ApprovalsRepo {
        ApprovalsRepo::new(self.pool.clone())
    }

    pub fn artifacts(&self) -> ArtifactsRepo {
        ArtifactsRepo::new(self.pool.clone())
    }

    pub fn ops(&self) -> OpsRepo {
        OpsRepo::new(self.pool.clone())
    }

    pub fn sandboxes(&self) -> SandboxesRepo {
        SandboxesRepo::new(self.pool.clone())
    }

    pub fn repositories(&self) -> RepositoriesRepo {
        RepositoriesRepo::new(self.pool.clone())
    }

    pub fn issues(&self) -> IssuesRepo {
        IssuesRepo::new(self.pool.clone())
    }

    pub fn workspace_ops(&self) -> WorkspaceOpsRepo {
        WorkspaceOpsRepo::new(self.pool.clone())
    }

    pub fn analytics(&self) -> AnalyticsRepo {
        AnalyticsRepo::new(self.pool.clone())
    }

    pub fn tokens_creds(&self) -> TokensCredsRepo {
        TokensCredsRepo::new(self.pool.clone())
    }

    pub fn governance(&self) -> GovernanceRepo {
        GovernanceRepo::new(self.pool.clone())
    }

    pub fn knowledge(&self) -> KnowledgeRepo {
        KnowledgeRepo::new(self.pool.clone())
    }

    pub fn notifications(&self) -> NotificationsRepo {
        NotificationsRepo::new(self.pool.clone())
    }

    pub fn previews_mrs(&self) -> PreviewsMrsRepo {
        PreviewsMrsRepo::new(self.pool.clone())
    }

    pub fn schedules_ext(&self) -> SchedulesExtRepo {
        SchedulesExtRepo::new(self.pool.clone())
    }

    pub fn shared_schedules(&self) -> SharedSchedulesRepo {
        SharedSchedulesRepo::new(self.pool.clone())
    }

    pub fn runners(&self) -> RunnersRepo {
        RunnersRepo::new(self.pool.clone())
    }

    pub fn assistant(&self) -> AssistantRepo {
        AssistantRepo::new(self.pool.clone())
    }

    pub fn eval_evolution(&self) -> EvalEvolutionRepo {
        EvalEvolutionRepo::new(self.pool.clone())
    }

    pub fn pricing(&self) -> PricingRepo {
        PricingRepo::new(self.pool.clone())
    }

    pub fn manager_interventions(&self) -> ManagerInterventionsRepo {
        ManagerInterventionsRepo::new(self.pool.clone())
    }

    pub fn sandbox_profiles(&self) -> SandboxProfilesRepo {
        SandboxProfilesRepo::new(self.pool.clone())
    }

    pub fn sandbox_events(&self) -> SandboxEventsRepo {
        SandboxEventsRepo::new(self.pool.clone())
    }

    pub fn sandbox_console(&self) -> SandboxConsoleRepo {
        SandboxConsoleRepo::new(self.pool.clone())
    }

    pub fn node_steers(&self) -> NodeSteersRepo {
        NodeSteersRepo::new(self.pool.clone())
    }

    pub fn toolhub(&self) -> ToolHubRepo {
        ToolHubRepo::new(self.pool.clone())
    }

    pub fn capability_requests(&self) -> CapabilityRequestsRepo {
        CapabilityRequestsRepo::new(self.pool.clone())
    }

    pub fn subflow_invocations(&self) -> SubflowInvocationsRepo {
        SubflowInvocationsRepo::new(self.pool.clone())
    }

    pub fn runtime_profiles(&self) -> RuntimeProfilesRepo {
        RuntimeProfilesRepo::new(self.pool.clone())
    }

    pub fn toolhub_metrics(&self) -> ToolHubMetricsRepo {
        ToolHubMetricsRepo::new(self.pool.clone())
    }

    pub fn sandboxes_tier(&self) -> SandboxesTierRepo {
        SandboxesTierRepo::new(self.pool.clone())
    }

    pub fn triage(&self) -> TriageRepo {
        TriageRepo::new(self.pool.clone())
    }

    pub fn pm_handoff(&self) -> PmHandoffRepo {
        PmHandoffRepo::new(self.pool.clone())
    }

    pub fn debug_pins(&self) -> DebugPinsRepo {
        DebugPinsRepo::new(self.pool.clone())
    }

    pub fn handoff_jobs(&self) -> HandoffJobsRepo {
        HandoffJobsRepo::new(self.pool.clone())
    }

    pub fn activity_refs(&self) -> ActivityRefsRepo {
        ActivityRefsRepo::new(self.pool.clone())
    }

    pub fn pm_views(&self) -> PmViewsRepo {
        PmViewsRepo::new(self.pool.clone())
    }

    pub fn claim_evo(&self) -> ClaimEvoRepo {
        ClaimEvoRepo::new(self.pool.clone())
    }

    pub fn concurrency_timers(&self) -> ConcurrencyTimersRepo {
        ConcurrencyTimersRepo::new(self.pool.clone())
    }

    pub fn executor_configs(&self) -> ExecutorConfigsRepo {
        ExecutorConfigsRepo::new(self.pool.clone())
    }

    pub fn mcp_receipts(&self) -> McpReceiptsRepo {
        McpReceiptsRepo::new(self.pool.clone())
    }

    /// 替换底层 `ArtifactBlobStore` 实现（供未来按需注入 S3 兼容对象存储后端）。
    pub fn with_blob_store(mut self, store: std::sync::Arc<dyn ArtifactBlobStore>) -> Self {
        self.blob_store = store;
        self
    }
}
