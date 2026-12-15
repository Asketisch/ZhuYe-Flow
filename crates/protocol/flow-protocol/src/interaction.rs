//! 节点交互式控制（暂停断点、结构化等待输入、前置节点跳转）共享契约。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 结构化人工输入字段类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputFieldType {
    /// 单行文本输入。
    #[default]
    Text,
    /// 多行文本输入。
    Textarea,
    /// 数值输入。
    Number,
    /// 布尔开关。
    Boolean,
    /// 单选枚举下拉。
    Select,
    /// 多选枚举。
    MultiSelect,
    /// 任意 JSON 结构。
    Json,
    /// 敏感输入（脱敏展示）。
    Secret,
}

/// 单个结构化输入字段定义。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputFieldSpec {
    /// 字段键名（写入 `human_input.<name>`，开启 `promote_to_var` 时同步写入全局 `variables.<name>`）。
    pub name: String,
    /// 前端展示标签。
    #[serde(default)]
    pub label: String,
    /// 字段类型。
    #[serde(default, alias = "type")]
    pub field_type: InputFieldType,
    /// 是否必填。
    #[serde(default)]
    pub required: bool,
    /// 可选默认值（未提交时自动回填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// 单选/多选候选值列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// 输入占位提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// 详细说明或帮助提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 是否同时将该字段提升写入 Run 全局变量。
    #[serde(default)]
    pub promote_to_var: bool,
}

/// 节点在执行前或执行后等待人工填写的输入表单声明。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeInputSpec {
    /// 展示给人工的引导问题或说明（支持 Jinja2 模板）。
    #[serde(default)]
    pub prompt: String,
    /// 结构化输入字段清单（为空时仍允许附带自由文本与变量补丁）。
    #[serde(default)]
    pub fields: Vec<InputFieldSpec>,
    /// 允许处理该交互的团队角色列表（空表示所有具备审批/运行权限的项目成员）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignee_roles: Vec<String>,
    /// 指定处理用户列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignee_users: Vec<Uuid>,
}

/// 全节点通用交互控制配置（任意 Task / Agent / SubFlow / Join 节点均可配置）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeInteractionSpec {
    /// 执行该节点前是否自动暂停等待人工确认。
    #[serde(default)]
    pub pause_before: bool,
    /// 执行该节点完成后是否自动暂停（审查产出后再放行下游）。
    #[serde(default)]
    pub pause_after: bool,
    /// 执行该节点前要求人工填写的结构化输入表单。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_input: Option<NodeInputSpec>,
    /// 执行该节点后要求人工填写的结构化输入表单。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_input: Option<NodeInputSpec>,
}

impl NodeInteractionSpec {
    /// 判断是否未配置任何节点级暂停或等待输入规则（用于 TOML/JSON 省略空块）。
    pub fn is_empty(&self) -> bool {
        !self.pause_before
            && !self.pause_after
            && self.before_input.is_none()
            && self.after_input.is_none()
    }
}

/// 节点交互记录大类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    /// 传统审批关口或 Agent 主动请求人工介入。
    #[default]
    Approval,
    /// 结构化等待输入。
    Input,
    /// 节点前/后断点暂停。
    Breakpoint,
}

impl InteractionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Input => "input",
            Self::Breakpoint => "breakpoint",
        }
    }
}

/// 节点交互触发阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionPhase {
    /// 节点启动执行器之前。
    Before,
    /// 节点执行期间（`Approval` 节点或 `GateDecision::Human`）。
    #[default]
    During,
    /// 节点执行器完成后、激活下游出边之前。
    After,
}

impl InteractionPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::During => "during",
            Self::After => "after",
        }
    }
}

/// Run 暂停中断策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseMode {
    /// 优雅暂停：等待当前正在运行的节点完成后再暂停（保留已完成产出）。
    #[default]
    AfterCurrent,
    /// 立即暂停：立即向正在运行的节点发取消信号并挂起，允许后续重跑该节点。
    Immediate,
}

impl PauseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AfterCurrent => "after_current",
            Self::Immediate => "immediate",
        }
    }
}

/// 回跳前置节点时的代码工作区（Git）处理策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceJumpPolicy {
    /// 保留当前工作区文件与代码修改，直接在当前状态上从前置节点重跑。
    #[default]
    Keep,
    /// 先 `git stash` 备份未提交变更，再安全切回目标前置节点执行前的 `git_head_sha`。
    RollbackGit,
}

impl WorkspaceJumpPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::RollbackGit => "rollback_git",
        }
    }
}

/// Run 运行期动态断点配置（无需修改工作流定义即可临时在任意节点前后暂停）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBreakpoints {
    /// 节点执行前暂停的目标节点 ID 列表。
    #[serde(default)]
    pub before: Vec<String>,
    /// 节点执行后暂停的目标节点 ID 列表。
    #[serde(default)]
    pub after: Vec<String>,
}

/// 挂起中的异步回跳指令（用于在 Run 处于 `running` 状态时请求跳转到前置节点）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PendingJumpSpec {
    /// 发起跳转的来源节点标识（可选）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_node_id: Option<String>,
    /// 目标前置节点标识。
    pub target_node_id: String,
    /// 跳转原因说明。
    #[serde(default)]
    pub reason: String,
    /// 附加给目标节点的引导反馈文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    /// 直接注入目标节点 `human_input` 的结构化键值。
    #[serde(default)]
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// 同步合并进 Run 全局 `variables` 的变量补丁。
    #[serde(default)]
    pub variables_patch: BTreeMap<String, serde_json::Value>,
    /// 工作区处理策略。
    #[serde(default)]
    pub workspace_policy: WorkspaceJumpPolicy,
    /// 发起人用户 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<Uuid>,
}

/// 可跳转前置节点候选详情（含影响范围预览与 Git Checkpoint）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JumpTargetCandidate {
    /// 候选节点 ID。
    pub node_id: String,
    /// 节点展示名称。
    pub title: String,
    /// 节点类型标识（如 `task` / `agent` / `approval`）。
    pub kind: String,
    /// 当前节点状态。
    pub status: String,
    /// 到当前节点的拓扑逆向跳数（0 表示本节点原地重跑）。
    pub distance: usize,
    /// 是否为当前节点自身。
    pub is_self: bool,
    /// 跳回该节点后将被重置为 `reworked` 的下游子图节点列表。
    pub reset_nodes: Vec<String>,
    /// 跳回后将被标为 `stale` 的既有有效产物数量。
    pub stale_artifact_count: usize,
    /// 该节点最近一次启动前记录的 Git HEAD 提交 SHA（用于可选回滚）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head_sha: Option<String>,
}
