//! 工作流 `extends` 继承增量契约。
//!
//! 允许基于平台内置通用 SOP 蓝图或同项目工作流进行增量派生，支持节点级
//! 覆写、移除、原位替换（如 Task 与 Agent 互换）、前后追加以及 `finally_nodes` 扩展。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::interaction::NodeInteractionSpec;
use crate::ir::{
    EdgeSpec, NodeSpec, SandboxSpec, WorkflowIr, WorkflowMetadata, WorkflowRequirement,
};
use crate::manager::WorkflowManagerSpec;

/// 单节点的局部覆写补丁。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeOverridePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_condition: Option<String>,
    /// 深度合并到目标节点的 `config`。
    #[serde(default)]
    pub config: BTreeMap<String, serde_json::Value>,
    /// 深度合并到目标节点的 `inject_variables`。
    #[serde(default)]
    pub inject_variables: BTreeMap<String, serde_json::Value>,
    /// 局部覆盖节点策略（超限、重试、返工目标等）。
    #[serde(default)]
    pub policy: BTreeMap<String, serde_json::Value>,
    /// 覆写节点交互断点与结构化等待输入配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction: Option<NodeInteractionSpec>,
    /// 覆写节点级沙箱配置补丁。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<crate::sandbox_ext::SandboxOverridePatch>,
    /// 覆写节点级运行时环境、技能、工具、MCP 与插件配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_override: Option<crate::runtime_profile::AgentNodeRuntimeOverride>,
}

/// 基于锚点的插入/替换节点条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnchoredNodeSpec {
    /// 目标锚点（支持节点 `id` 或 `id#n`）。
    pub anchor: String,
    /// 新节点完整定义。
    #[serde(flatten)]
    pub node: NodeSpec,
}

/// 声明 `extends` 的增量工作流 TOML 文档模型。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkflowDeltaSpec {
    #[serde(default)]
    pub schema_version: Option<String>,
    pub key: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// 父工作流或蓝图键名。
    pub extends: String,
    #[serde(default)]
    pub metadata: Option<WorkflowMetadata>,
    #[serde(default)]
    pub requirements: Vec<WorkflowRequirement>,
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub sandbox: Option<SandboxSpec>,
    /// 字段级沙箱覆写补丁（优先于父配置逐字段合并）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_patch: Option<crate::sandbox_ext::SandboxOverridePatch>,
    /// 按节点标识（或 `id#n`）覆写属性与配置。
    #[serde(default)]
    pub node_overrides: BTreeMap<String, NodeOverridePatch>,
    /// 移除主链中指定节点标识。
    #[serde(default)]
    pub remove_nodes: Vec<String>,
    /// 原位替换主链锚点节点（支持 Task 与 Agent 互换）。
    #[serde(default)]
    pub replace_nodes: Vec<AnchoredNodeSpec>,
    /// 在主链头部追加节点。
    #[serde(default)]
    pub prepend_nodes: Vec<NodeSpec>,
    /// 在主链尾部追加节点。
    #[serde(default)]
    pub append_nodes: Vec<NodeSpec>,
    /// 在指定锚点之后插入节点。
    #[serde(default)]
    pub append_after: Vec<AnchoredNodeSpec>,
    /// 在指定锚点之前插入节点。
    #[serde(default)]
    pub prepend_before: Vec<AnchoredNodeSpec>,
    /// 额外追加或替换的显式边。
    #[serde(default)]
    pub edges: Vec<EdgeSpec>,
    /// Finally 节点覆写。
    #[serde(default)]
    pub finally_node_overrides: BTreeMap<String, NodeOverridePatch>,
    /// 移除指定 Finally 节点。
    #[serde(default)]
    pub remove_finally_nodes: Vec<String>,
    /// 原位替换 Finally 节点。
    #[serde(default)]
    pub replace_finally_nodes: Vec<AnchoredNodeSpec>,
    /// 在 Finally 队列头部追加。
    #[serde(default)]
    pub prepend_finally_nodes: Vec<NodeSpec>,
    /// 在 Finally 队列尾部追加。
    #[serde(default)]
    pub append_finally_nodes: Vec<NodeSpec>,
    /// 覆写工作流级管理 Agent 配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<WorkflowManagerSpec>,
}

/// 统一 TOML 文档枚举：既可直接表示完整工作流，也可表示 `extends` 增量派生定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum WorkflowTomlDocument {
    /// 含 `extends` 的增量派生定义。
    Delta(WorkflowDeltaSpec),
    /// 完整独立工作流 IR。
    Full(WorkflowIr),
}
