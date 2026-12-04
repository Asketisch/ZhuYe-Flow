//! `flow-protocol` —— `ZhuYe-Flow` 全链路共享契约层（L0）。
//!
//! 定义统一工作流中间表示（[`WorkflowIr`]）、`extends` 继承增量模型、资产目录规格、
//! 运行期状态/预检模型、结构化门禁决策（[`GateResult`]）以及实时事件信封（[`FlowEvent`]）。

#![deny(warnings)]

pub mod catalog;
pub mod event;
pub mod gate;
pub mod inheritance;
pub mod ir;
pub mod run;

pub use catalog::{AgentHookSpec, AgentRoleSpec, McpServerSpec, McpTransport, SkillSpec};
pub use event::{FlowEvent, FlowEventCategory, from_zhuye_event};
pub use gate::{GateDecision, GateFinding, GateResult};
pub use inheritance::{
    AnchoredNodeSpec, NodeOverridePatch, WorkflowDeltaSpec, WorkflowTomlDocument,
};
pub use ir::{
    AgentSelfLoopPolicy, ArtifactContract, EdgeCondition, EdgeSpec, JoinRule, NodeExecutionPolicy,
    NodeKind, NodeSpec, NodeUiMeta, SandboxSpec, VerificationGate, WorkflowIr, WorkflowMetadata,
    WorkflowRequirement,
};
pub use run::{
    ApprovalDecision, ApprovalStatus, CredentialScope, NodeRunRecord, NodeRunStatus,
    PreflightIssue, PreflightReport, RouteDecision, RunStatus, TokenUsage, WorkflowSnapshot,
};
