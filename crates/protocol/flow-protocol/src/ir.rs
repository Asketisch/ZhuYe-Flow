//! 统一工作流中间表示（IR）类型定义。
//!
//! 支持 Web 画布与 TOML 配置无损双向映射，并包含 `extends` 继承元数据与
//! `finally_nodes` 收尾队列声明。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::governance::PreviewContract;
pub use crate::interaction::NodeInteractionSpec;
pub use crate::manager::WorkflowManagerSpec;
pub use crate::sandbox::SandboxSpec;

fn default_schema_version() -> String {
    "v1".to_string()
}

fn default_true() -> bool {
    true
}

/// 工作流统计归类与业务泳道元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowMetadata {
    /// 指标分类（例如 feature / bugfix / ops）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_category: Option<String>,
    /// 角色泳道标识（例如 product / frontend / backend / qa）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sop_lane: Option<String>,
    /// 自定义检索标签。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 可选：默认关联的项目代码仓库名称或 UUID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_ref: Option<String>,
    /// 可选：默认基准分支（覆盖仓库 `default_branch`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_base_branch: Option<String>,
    /// 可选：静态构建产物预览站点契约。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<PreviewContract>,
    /// 可选：首选执行机名称或 UUID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_runner: Option<String>,
    /// 可选：执行池策略（`auto` / `cloud` / `runner`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_pool: Option<String>,
}

/// 工作流启动前预检依赖声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRequirement {
    /// 稳定依赖标识（例如 `git_token` / `llm_api_key`）。
    pub key: String,
    /// 关联节点标识（为空表示工作流全局依赖）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// 展示标签。
    pub label: String,
    /// 缺失时的引导提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// 节点声明的产物输出契约（路径相对节点工作区根目录）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactContract {
    /// 产物逻辑名称。
    pub name: String,
    /// 相对于工作区根目录的文件路径。
    pub path: String,
    /// MIME 类型（默认 `text/markdown`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// 是否为节点成功必须产出的交付物。
    #[serde(default)]
    pub required: bool,
}

/// 节点执行后继的声明式条件。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EdgeCondition {
    /// 无条件执行。
    Always,
    /// 上游节点成功时执行（默认）。
    #[default]
    OnSuccess,
    /// 上游节点失败时触发补偿分支。
    OnFailure,
    /// 匹配节点提交的路由标签。
    RouteLabel { values: Vec<String> },
    /// 校验指定 JSON 产物内指针字段的标量值。
    ArtifactPointer {
        artifact: String,
        pointer: String,
        equals: serde_json::Value,
    },
    /// 同源其他条件边均未命中时的兜底边。
    Default,
}

/// DAG 有向边定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeSpec {
    /// 边唯一标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 源节点标识。
    pub source: String,
    /// 目标节点标识。
    pub target: String,
    /// 触发条件。
    #[serde(default)]
    pub condition: EdgeCondition,
}

/// 多分支汇聚策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinRule {
    /// 所有上游前驱均须成功，任一被跳过或失败则跳过本节点。
    #[default]
    AllSuccess,
    /// 至少一个上游成功且其余未失败即可推进（条件分支汇合常用）。
    NoneFailedMinOneSuccess,
    /// 任意一个上游成功即触发。
    AnySuccess,
}

/// 确定性验证门禁（可在 Agent 节点之后自动执行命令校验）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationGate {
    /// 门禁名称。
    pub name: String,
    /// 执行命令列表。
    #[serde(default)]
    pub commands: Vec<String>,
    /// 是否强校验通过。
    #[serde(default = "default_true")]
    pub required: bool,
}

/// 单节点内部自纠错循环策略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSelfLoopPolicy {
    /// 是否启用内部自纠错。
    #[serde(default)]
    pub enabled: bool,
    /// 单次节点执行内最大迭代次数上限。
    pub max_iterations: u32,
    /// 耗尽迭代后动作：`fail` 或 `human`。
    #[serde(default)]
    pub on_exhausted: String,
}

/// 节点失败处理策略（参考 Dify `ErrorStrategy`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeErrorStrategy {
    /// 失败向上冒泡（默认）。
    #[default]
    Fail,
    /// 走 `OnFailure` 分支边（不直接终止 Run）。
    FailBranch,
    /// 使用 `default_output` 兜底输出继续推进。
    DefaultValue,
}

/// 节点观测追踪载荷策略（参考 LangGraph `TracePolicy`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePolicy {
    #[default]
    Full,
    Summary,
    OmitPayload,
}

/// 节点失败与返工策略。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeExecutionPolicy {
    /// 单次执行超时秒数（`start_to_close`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// 排队到开始执行超时秒数（`schedule_to_start`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_to_start_timeout_secs: Option<u64>,
    /// 无事件进展超时秒数（双钟看门狗 `idle_timeout`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_secs: Option<u64>,
    /// 自动重试次数（不含首次）。
    #[serde(default)]
    pub max_retries: u32,
    /// 指数退避初始间隔（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_initial_secs: Option<f64>,
    /// 指数退避最大间隔（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_max_secs: Option<f64>,
    /// 退避倍率（默认 2.0）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backoff_coeff: Option<f64>,
    /// 命中即中止重试的不可重试错误特征子串（大小写不敏感）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub non_retryable_errors: Vec<String>,
    /// 失败处理策略（默认直接失败）。
    #[serde(default)]
    pub on_error: NodeErrorStrategy,
    /// 当 `on_error = default_value` 时回填的兜底输出载荷。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_output: Option<serde_json::Value>,
    /// 软失败标志：失败转为警告状态不阻断下游汇合。
    #[serde(default)]
    pub allow_failure: bool,
    /// 追踪事件载荷粒度控制。
    #[serde(default)]
    pub trace_policy: TracePolicy,
    /// 是否启用确定性节点内容哈希缓存短路。
    #[serde(default)]
    pub cache_enabled: bool,
    /// 缓存 TTL 秒数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_ttl_secs: Option<u64>,
    /// 最大允许返工次数（防止返工环无限执行）。
    #[serde(default)]
    pub max_reworks: u32,
    /// 整次 Run 中节点最大执行次数限制。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<u32>,
    /// 失败/驳回时打回的上游目标节点标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_to: Option<String>,
    /// 允许自动/手动回跳的前置节点白名单（空表示允许任意拓扑前置节点）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_jump_targets: Vec<String>,
}

/// 画布节点位置元数据。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeUiMeta {
    pub x: f64,
    pub y: f64,
}

/// 节点种类枚举：区分确定性 Task、AI Agent 与协作控制节点。
///
/// 依据：单份工作流通常仅含数十个节点，`Agent` 变体内联扁平 `runtime_override` 可保持
/// TOML/JSON 契约直观且避免在控制面与测试套件中引入额外间接装箱。
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeKind {
    /// 确定性任务节点（Shell / HTTP / Git / Artifact / Transform）。
    Task { executor: String },
    /// AI Agent 协作节点（支持关联复用 Role 或内联覆写 Harness/Model）。
    Agent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_prompt: Option<String>,
        #[serde(default)]
        verification: Vec<VerificationGate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        self_loop: Option<AgentSelfLoopPolicy>,
        /// 节点级显式绑定的 ToolHub 工具选择器列表（与角色绑定合并生效）。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        toolhub_tools: Vec<String>,
        /// 可选：节点级动态能力扩展策略（覆写工作流级默认策略）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capability_policy: Option<crate::toolhub::CapabilityExtensionPolicy>,
        /// 可选：节点级动态子工作流调用策略（覆写工作流级默认策略）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subflow_policy: Option<SubflowInvocationPolicy>,
        /// 扁平节点级运行时环境、技能、工具、MCP 与插件覆盖。
        #[serde(flatten, default)]
        runtime_override: crate::runtime_profile::AgentNodeRuntimeOverride,
    },
    /// 人工审批关口。
    Approval {
        prompt: String,
        #[serde(default)]
        assignee_roles: Vec<String>,
        #[serde(default)]
        assignee_users: Vec<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reject_to: Option<String>,
    },
    /// 子工作流调用节点（默认挂起父流并释放租约，子流结束后自动唤醒续跑）。
    SubFlow {
        workflow_ref: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version_pin: Option<i32>,
        #[serde(default)]
        input_mapping: BTreeMap<String, String>,
        #[serde(default)]
        mode: SubFlowExecutionMode,
        #[serde(default)]
        output_mapping: BTreeMap<String, String>,
        #[serde(default)]
        on_failure: SubFlowFailurePolicy,
        #[serde(default)]
        sandbox_policy: SubFlowSandboxPolicy,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_secs: Option<u64>,
    },
    /// 多子代理评议与主代理定论节点（基于上游 `DiscussionOrchestrator`）。
    Discussion {
        topic: String,
        #[serde(default)]
        mode: crate::discussion::DiscussionModeSpec,
        #[serde(default = "crate::discussion::default_discussion_max_rounds")]
        max_rounds: u32,
        #[serde(default = "crate::discussion::default_discussion_consensus_window")]
        consensus_window: u32,
        #[serde(default)]
        judge: bool,
        #[serde(default)]
        participants: Vec<crate::discussion::DiscussionParticipantSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lead: Option<crate::discussion::DiscussionLeadSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_artifact: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verdict_artifact: Option<String>,
    },
    /// 条件分支显式汇合节点。
    Join,
}

pub use crate::subflow::{
    DynamicSubflowPayload, SubFlowExecutionMode, SubFlowFailurePolicy, SubFlowSandboxPolicy,
    SubflowInvocationPolicy,
};

/// 工作流节点完整定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeSpec {
    /// 节点实例唯一标识（用于边引用、继承锚点与执行次数统计）。
    pub id: String,
    /// 展示名称。
    pub title: String,
    /// 节点类型与专有配置。
    #[serde(flatten)]
    pub kind: NodeKind,
    /// 是否启用该节点。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 节点局部配置（渲染后仅本节点可见，不污染全局上下文）。
    #[serde(default)]
    pub config: BTreeMap<String, serde_json::Value>,
    /// 显式变量提升（渲染后覆盖写入全局共享变量）。
    #[serde(default)]
    pub inject_variables: BTreeMap<String, serde_json::Value>,
    /// 条件跳过表达式（渲染为真值时跳过本节点）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_condition: Option<String>,
    /// 产物输出契约列表。
    #[serde(default)]
    pub artifact_outputs: Vec<ArtifactContract>,
    /// 上游分支汇合规则。
    #[serde(default)]
    pub join_rule: JoinRule,
    /// 超时、重试与返工策略。
    #[serde(default)]
    pub policy: NodeExecutionPolicy,
    /// 可选画布坐标元数据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<NodeUiMeta>,
    /// 节点级断点暂停与结构化等待输入交互配置。
    #[serde(default, skip_serializing_if = "NodeInteractionSpec::is_empty")]
    pub interaction: NodeInteractionSpec,
    /// 可选：节点级沙箱配置覆写补丁（继承并按字段覆写工作流级沙箱配置）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<crate::sandbox_ext::SandboxOverridePatch>,
}

/// 统一工作流中间表示（IR）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowIr {
    /// 契约版本（当前为 `v1`）。
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    /// 工作流唯一键。
    pub key: String,
    /// 工作流展示名称。
    pub name: String,
    /// 工作流说明。
    #[serde(default)]
    pub description: String,
    /// 可选：父蓝图或父工作流键名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// 统计与分类元数据。
    #[serde(default)]
    pub metadata: WorkflowMetadata,
    /// 启动前依赖预检项。
    #[serde(default)]
    pub requirements: Vec<WorkflowRequirement>,
    /// 默认共享变量。
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
    /// 沙箱隔离策略。
    #[serde(default)]
    pub sandbox: SandboxSpec,
    /// 主流程节点列表。
    pub nodes: Vec<NodeSpec>,
    /// 有向边集合；缺省时按 `nodes` 顺序自动推演顺序链路。
    #[serde(default)]
    pub edges: Vec<EdgeSpec>,
    /// 收尾节点队列（无论主流程成功、失败或取消均必然执行）。
    #[serde(default)]
    pub finally_nodes: Vec<NodeSpec>,
    /// 可选：工作流级管理 Agent 监督配置（故障决策与终态全量日志复盘）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<WorkflowManagerSpec>,
    /// 可选：工作流级默认动态能力扩展策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_policy: Option<crate::toolhub::CapabilityExtensionPolicy>,
    /// 可选：工作流级默认动态子工作流调用策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subflow_policy: Option<SubflowInvocationPolicy>,
}
