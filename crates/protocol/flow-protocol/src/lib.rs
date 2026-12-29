//! `flow-protocol` —— `ZhuYe-Flow` 全链路共享契约层（L0）。
//!
//! 定义统一工作流中间表示（[`WorkflowIr`]）、`extends` 继承增量模型、资产目录规格、
//! 运行期状态/预检模型、结构化门禁决策（[`GateResult`]）以及实时事件信封（[`FlowEvent`]）。

#![deny(warnings)]

pub mod assistant;
pub mod catalog;
pub mod discussion;
pub mod eval_runner;
pub mod event;
pub mod executor_config;
pub mod gate;
pub mod governance;
pub mod inheritance;
pub mod interaction;
pub mod ir;
pub mod manager;
pub mod observability;
pub mod p0_collab;
pub mod roadmap;
pub mod run;
pub mod runtime_profile;
pub mod sandbox;
pub mod sandbox_ext;
pub mod subflow;
pub mod toolhub;
pub mod toolhub_governance;
pub mod workspace;

pub use roadmap::{
    ActorAssigneeType, BetaBinomialScore, ClaimOutcome, ClaimReason, CommentEntryKind,
    DebugRunOptions, ForkRunSpec, GraphPatchOp, OMITTED_SCRIPT_PLACEHOLDER, ParsedEntityRef,
    RUNNER_CAP_ACP, RUNNER_CAP_DOCKER_EXEC, RUNNER_CAP_EGRESS_PROXY, RUNNER_CAP_WORKTREE, RunKind,
};

pub use assistant::{
    AssistantActivityEvent, AssistantAssetRef, AssistantChatRequest, AssistantPermissionMode,
    AssistantRef, AssistantSessionSummary, ExecutorDescriptor, ExecutorModelOption,
};
pub use catalog::{
    AgentHookSpec, AgentRoleSpec, CustomHarnessSpec, McpServerSpec, McpTransport, RepositorySpec,
    RuleSpec, SUPPORTED_HARNESSES, SkillSpec, supported_harness_keys,
};
pub use discussion::{
    CapabilityRequestAction, CouncilDecisionKind, CouncilVerdict, DiscussionLeadSpec,
    DiscussionModeSpec, DiscussionParticipantSpec,
};
pub use eval_runner::{
    RunEvalDimension, RunEvalRecommendation, RunEvaluationReport, RunnerRuntimeInfo,
    RunnerTaskBrief,
};
pub use event::{FlowEvent, FlowEventCategory, from_zhuye_event};
pub use executor_config::{
    ExecutorModelConfigSummary, FetchExecutorModelsReq, FetchExecutorModelsResp,
    FetchedModelOption, ModelApiProtocol, UpsertExecutorModelConfigReq,
};
pub use gate::{GateDecision, GateFinding, GateResult};
pub use governance::{
    BusinessDeliveryMetrics, BusinessDomainReportItem, KnowledgeConnectorSummary,
    KnowledgeSearchHit, PreviewContract, RunPreviewSummary, ScheduleParameterSpec,
};
pub use inheritance::{
    AnchoredNodeSpec, NodeOverridePatch, WorkflowDeltaSpec, WorkflowTomlDocument,
};
pub use interaction::{
    InputFieldSpec, InputFieldType, InteractionKind, InteractionPhase, JumpTargetCandidate,
    NodeInputSpec, NodeInteractionSpec, PauseMode, PendingJumpSpec, RuntimeBreakpoints,
    WorkspaceJumpPolicy,
};
pub use ir::{
    AgentSelfLoopPolicy, ArtifactContract, DynamicSubflowPayload, EdgeCondition, EdgeSpec,
    JoinRule, NodeErrorStrategy, NodeExecutionPolicy, NodeKind, NodeSpec, NodeUiMeta,
    SubFlowExecutionMode, SubFlowFailurePolicy, SubFlowSandboxPolicy, SubflowInvocationPolicy,
    TracePolicy, VerificationGate, WorkflowIr, WorkflowManagerSpec, WorkflowMetadata,
    WorkflowRequirement,
};
pub use manager::{
    ManagerDecision, ManagerDecisionAction, ManagerInterventionSummary, ManagerTrigger,
    NodeReportEntry, NodeReportStatus,
};
pub use observability::{
    AgentTraceItem, AgentTraceKind, ChildRunSummary, DispatchReason, FailureReason, GateSummary,
    MacroNodeProgress, NodeContextReceipt, NodePhaseTiming, NodeSteerRecord, RunProgressOverview,
    RunSandboxSummary,
};
pub use p0_collab::{
    ApprovalEvidenceArtifact, ApprovalEvidenceSummary, StructuredQuestionAnswer,
    StructuredQuestionField, StructuredQuestionSpec, TriageDuplicateCandidate, TriageItemSummary,
    TriageStatus, TriageSuggestion,
};
pub use run::{
    ApprovalDecision, ApprovalStatus, CredentialScope, NodeRunRecord, NodeRunStatus,
    PreflightIssue, PreflightReport, RouteDecision, RunGitContext, RunStatus, TokenUsage,
    WorkflowSnapshot,
};
pub use runtime_profile::{AgentNodeRuntimeOverride, AgentRuntimeProfileSpec, AssetMergeMode};
pub use sandbox::{
    SandboxDriver, SandboxIdleTierPolicy, SandboxMode, SandboxSnapshotKind, SandboxSpec,
    SandboxStatus, SandboxTier, WorkerHeadroomSnapshot,
};
pub use sandbox_ext::{
    DockerRuntimeInfo, SandboxDriftPolicy, SandboxEnvSpec, SandboxGcItem, SandboxGcReport,
    SandboxLlmRelayMode, SandboxLogChunk, SandboxMountSpec, SandboxNetworkMode,
    SandboxOverridePatch, SandboxPortSpec, SandboxProcessEntry, SandboxPullPolicy,
    SandboxRuntimeSnapshot, SandboxSecuritySpec, SandboxStatsSample,
};
pub use toolhub::{
    CapabilityExtensionMode, CapabilityExtensionPolicy, CapabilityRequestPayload,
    CompositeToolStep, ScriptLanguage, ToolHubCatalogEntry, ToolHubGovernancePolicy, ToolHubSpec,
    ToolHubStatus, ToolRiskLevel, ToolRuntimeKind, ToolRuntimeSpec, ToolTestCase,
    ToolTestCaseResult, ToolVerificationReport,
};
pub use workspace::{
    AnalyticsSnapshot, AnalyticsTrendPoint, WorkflowMetricItem, WorkspaceDiffSummary,
    WorkspaceExecResult, WorkspaceFileContent, WorkspaceGitChange, WorkspaceSearchHit,
    WorkspaceTreeEntry,
};
