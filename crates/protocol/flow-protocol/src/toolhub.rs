//! 内置 ToolHub 工具目录与动态能力扩展（造工具工作流）核心契约。
//!
//! 覆盖五种工具运行时形态（`script` / `http_template` / `composite` / `mcp_adapter` / `wasm`）、
//! 测试用例与验证报告、动态能力扩展请求以及项目级治理策略。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_true() -> bool {
    true
}

fn default_version() -> String {
    "0.1.0".to_string()
}

fn default_category() -> String {
    "general".to_string()
}

fn default_tool_timeout_secs() -> u64 {
    30
}

fn default_http_method() -> String {
    "GET".to_string()
}

fn default_input_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {}
    })
}

fn default_forge_workflow_key() -> String {
    "builtin-tool-forge".to_string()
}

fn default_max_requests_per_run() -> u32 {
    2
}

/// ToolHub 支持的五种工具运行时形态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRuntimeKind {
    /// 受控沙箱脚本（Python / Shell / Node，JSON stdin → stdout）。
    #[default]
    Script,
    /// 声明式 HTTP/API 模板封装（结合 Vault 凭据与出站白名单）。
    HttpTemplate,
    /// 动态内容组装与多工具组合编排器（严格 Jinja2 模板 + 子工具流水线）。
    Composite,
    /// 现有 MCP Server 工具的统一索引与适配桥接。
    McpAdapter,
    /// 遵循 `zhuye:plugin/zhuye-tool` WIT 契约的进程内 WASM 组件。
    Wasm,
}

impl ToolRuntimeKind {
    /// 返回稳定字符串标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::HttpTemplate => "http_template",
            Self::Composite => "composite",
            Self::McpAdapter => "mcp_adapter",
            Self::Wasm => "wasm",
        }
    }

    /// 从字符串解析运行时形态。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "script" => Some(Self::Script),
            "http_template" => Some(Self::HttpTemplate),
            "composite" => Some(Self::Composite),
            "mcp_adapter" => Some(Self::McpAdapter),
            "wasm" => Some(Self::Wasm),
            _ => None,
        }
    }
}

/// 沙箱脚本工具支持的解释器语言。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptLanguage {
    #[default]
    Python,
    Shell,
    Node,
}

impl ScriptLanguage {
    /// 返回语言标识字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Shell => "shell",
            Self::Node => "node",
        }
    }
}

/// `Composite` 动态组装工具中的单步子工具调用声明。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompositeToolStep {
    /// 步骤唯一标识（供后续步骤和 `output_template` 通过 `steps.<id>` 引用）。
    pub id: String,
    /// 要调用的 ToolHub 工具 key。
    pub tool_key: String,
    /// 可选：锁定目标工具版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 步骤入参 JSON 模板（支持严格模式 Jinja2 渲染）。
    #[serde(default)]
    pub input_template: Value,
}

/// 工具运行时完整配置（五形态判别联合）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "runtime_kind", rename_all = "snake_case")]
pub enum ToolRuntimeSpec {
    /// 受控沙箱脚本执行。
    Script {
        #[serde(default)]
        language: ScriptLanguage,
        /// 主入口脚本源码（从 stdin 读取 JSON 参数，向 stdout 输出 JSON 或文本）。
        entrypoint_code: String,
        /// 可选附加辅助文件（相对路径 → 文本内容）。
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        files: BTreeMap<String, String>,
        #[serde(default = "default_tool_timeout_secs")]
        timeout_secs: u64,
    },
    /// 声明式 HTTP/API 模板调用。
    HttpTemplate {
        #[serde(default = "default_http_method")]
        method: String,
        /// 目标 URL 模板（支持 `{{ input.xxx }}` 与 `{{ env.xxx }}` 严格渲染）。
        url_template: String,
        /// 请求头键值模板映射。
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        headers_template: BTreeMap<String, String>,
        /// 可选 JSON 请求体模板。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_template: Option<Value>,
        /// 可选 JSON Pointer（例如 `/data/items`），用于从响应中提取结构化结果。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_pointer: Option<String>,
        #[serde(default = "default_tool_timeout_secs")]
        timeout_secs: u64,
    },
    /// 动态内容组装与组合编排工具。
    Composite {
        /// 可选前置子工具调用流水线（按顺序执行，空列表表示纯模板动态组装器）。
        #[serde(default)]
        steps: Vec<CompositeToolStep>,
        /// 最终输出组装模板（严格模式 Jinja2，可访问 `input` 与 `steps.<id>`）。
        output_template: String,
    },
    /// 绑定已有 MCP Server 的单个远端工具。
    McpAdapter {
        /// 平台已注册的 `McpServerSpec.key`。
        mcp_server_key: String,
        /// 目标 MCP Server 暴露的工具名。
        remote_tool_name: String,
    },
    /// 遵循 `zhuye:plugin/zhuye-tool` WIT 规范的 WASM 组件工具。
    Wasm {
        /// 不可变 `.wasm` 二进制产物 URI（`local://...` 或工作区相对路径用于研发期验证）。
        artifact_uri: String,
        /// 64 位小写 hex SHA-256 摘要，加载前强制完整性校验。
        sha256: String,
        /// 可选 Ed25519 十六进制签名（启用签名校验策略时使用）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature_hex: Option<String>,
        /// 可选组件初始化 JSON 配置（透传给 `host-context::get-config`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config_json: Option<String>,
        #[serde(default = "default_tool_timeout_secs")]
        timeout_secs: u64,
    },
}

impl ToolRuntimeSpec {
    /// 返回当前运行时的种类枚举。
    pub fn kind(&self) -> ToolRuntimeKind {
        match self {
            Self::Script { .. } => ToolRuntimeKind::Script,
            Self::HttpTemplate { .. } => ToolRuntimeKind::HttpTemplate,
            Self::Composite { .. } => ToolRuntimeKind::Composite,
            Self::McpAdapter { .. } => ToolRuntimeKind::McpAdapter,
            Self::Wasm { .. } => ToolRuntimeKind::Wasm,
        }
    }
}

/// 工具确定性验证测试用例。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolTestCase {
    /// 用例名称。
    pub name: String,
    /// 输入参数 JSON 对象。
    #[serde(default)]
    pub input: Value,
    /// 预期是否执行成功（默认 `true`）。
    #[serde(default = "default_true")]
    pub expect_ok: bool,
    /// 可选：预期输出 JSON 包含的子集结构。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_json_subset: Option<Value>,
    /// 可选：预期输出文本中必须包含的子串清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_text_contains: Vec<String>,
}

/// ToolHub 工具生命周期状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolHubStatus {
    #[default]
    Draft,
    InReview,
    Verified,
    Published,
    Deprecated,
}

impl ToolHubStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::InReview => "in_review",
            Self::Verified => "verified",
            Self::Published => "published",
            Self::Deprecated => "deprecated",
        }
    }
}

/// 工具安全风险等级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRiskLevel {
    Low,
    #[default]
    Medium,
    High,
}

impl ToolRiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// ToolHub 可复用工具完整规格（支持 TOML / JSON 双向序列化与快照冻结）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolHubSpec {
    /// 工具唯一键（例如 `json-schema-validator`）。
    pub key: String,
    /// 展示名称。
    pub name: String,
    /// 面向 Agent 与人类检索的功能说明。
    #[serde(default)]
    pub description: String,
    /// 语义化版本号（如 `1.0.0`）。
    #[serde(default = "default_version")]
    pub version: String,
    /// 分类（例如 `data` / `content` / `integration` / `code` / `general`）。
    #[serde(default = "default_category")]
    pub category: String,
    /// 检索与批量绑定标签列表。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 当前生命周期状态。
    #[serde(default)]
    pub status: ToolHubStatus,
    /// 安全风险等级。
    #[serde(default)]
    pub risk_level: ToolRiskLevel,
    /// 是否声明为只读工具（只读角色/节点允许安全调用）。
    #[serde(default)]
    pub readonly: bool,
    /// 入参 JSON Schema（供 LLM 工具调用与静态校验）。
    #[serde(default = "default_input_schema")]
    pub input_schema: Value,
    /// 可选出参 JSON Schema。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// 执行所需 Vault 凭据名称清单。
    #[serde(default)]
    pub required_secrets: Vec<String>,
    /// 允许访问的外部域名白名单（空表示默认禁网）。
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// 运行时实现配置。
    pub runtime: ToolRuntimeSpec,
    /// 随工具附带的确定性回归测试用例集。
    #[serde(default)]
    pub test_cases: Vec<ToolTestCase>,
    /// 是否允许通过控制面 MCP 网关对外导出。
    #[serde(default)]
    pub export_as_mcp: bool,
    /// 是否跨项目只读共享。
    #[serde(default)]
    pub shared: bool,
}

/// 面向 Agent `toolhub_search` 工具的精简目录条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolHubCatalogEntry {
    pub key: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub runtime_kind: ToolRuntimeKind,
    #[serde(default)]
    pub tags: Vec<String>,
    pub readonly: bool,
    pub risk_level: ToolRiskLevel,
    #[serde(default = "default_input_schema")]
    pub input_schema: Value,
}

impl From<&ToolHubSpec> for ToolHubCatalogEntry {
    fn from(spec: &ToolHubSpec) -> Self {
        Self {
            key: spec.key.clone(),
            name: spec.name.clone(),
            description: spec.description.clone(),
            version: spec.version.clone(),
            category: spec.category.clone(),
            runtime_kind: spec.runtime.kind(),
            tags: spec.tags.clone(),
            readonly: spec.readonly,
            risk_level: spec.risk_level,
            input_schema: spec.input_schema.clone(),
        }
    }
}

/// 动态能力扩展触发后的衔接模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityExtensionMode {
    /// 挂起当前 Run 等待独立造工具流发布后热加载新工具并自动续跑。
    #[default]
    WaitAndResume,
    /// 异步触发独立造工具流，原 Run 按自身策略降级继续或等待人工介入。
    Async,
}

impl CapabilityExtensionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WaitAndResume => "wait_and_resume",
            Self::Async => "async",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wait_and_resume" | "blocking" => Some(Self::WaitAndResume),
            "async" => Some(Self::Async),
            _ => None,
        }
    }
}

/// 工作流级或节点级动态能力扩展策略声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityExtensionPolicy {
    /// 是否允许在运行期间触发动态造工具工作流。
    #[serde(default)]
    pub enabled: bool,
    /// 默认衔接模式（默认 `wait_and_resume`）。
    #[serde(default)]
    pub default_mode: CapabilityExtensionMode,
    /// 独立造工具工作流 key（默认 `builtin-tool-forge`，可被项目自定义覆盖）。
    #[serde(default = "default_forge_workflow_key")]
    pub forge_workflow_key: String,
    /// 单次 Run 允许触发能力扩展的最大次数上限（防止失控循环）。
    #[serde(default = "default_max_requests_per_run")]
    pub max_requests_per_run: u32,
    /// 可选覆写：测试全绿时是否自动发布（未设置时继承项目治理策略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_publish_on_green: Option<bool>,
    /// 可选覆写：低风险工具是否跳过计划人工审批（未设置时继承项目治理策略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_plan_approval_for_low_risk: Option<bool>,
}

impl Default for CapabilityExtensionPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            default_mode: CapabilityExtensionMode::WaitAndResume,
            forge_workflow_key: default_forge_workflow_key(),
            max_requests_per_run: default_max_requests_per_run(),
            auto_publish_on_green: None,
            skip_plan_approval_for_low_risk: None,
        }
    }
}

/// Agent / 管理 Agent / 人工提交的结构化动态能力扩展需求载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CapabilityRequestPayload {
    /// 需求标题。
    pub title: String,
    /// 遇到的具体问题、复杂度瓶颈或动态内容组装场景说明。
    pub problem_statement: String,
    /// 期望沉淀的工具唯一键（可选，缺省由规划节点规范化生成）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desired_tool_key: Option<String>,
    /// 建议的工具运行时形态（`script` / `http_template` / `composite` / `mcp_adapter` / `wasm`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_runtime: Option<ToolRuntimeKind>,
    /// 期望的入参 JSON Schema 草案。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
    /// 期望输出结构或内容格式描述。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_output: Option<String>,
    /// 建议的验收样例用例列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sample_cases: Vec<ToolTestCase>,
    /// 若检索发现 ToolHub 已有现成工具，可直接指定复用 key 跳过研发直接热挂载。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_existing_key: Option<String>,
    /// 请求方偏好的衔接模式（未填时采用策略默认值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CapabilityExtensionMode>,
    /// 扩展动作：新建（默认）或对既有工具自迭代。
    #[serde(default)]
    pub action: crate::discussion::CapabilityRequestAction,
    /// 自迭代目标工具 key。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tool_key: Option<String>,
    /// 自迭代基线版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tool_version: Option<String>,
    /// 触发自迭代的失败证据或痛点摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_evidence: Option<String>,
    /// 前置多子代理评议结论（可选）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub council_verdict: Option<crate::discussion::CouncilVerdict>,
}

pub use crate::toolhub_governance::{
    ToolHubGovernancePolicy, ToolTestCaseResult, ToolVerificationReport,
};
