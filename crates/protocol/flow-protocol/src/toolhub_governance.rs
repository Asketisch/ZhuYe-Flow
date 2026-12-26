#![deny(warnings)]
//! ToolHub 治理策略与验证报告契约（从 `toolhub.rs` 拆分以维持单文件行数上限）。

use serde::{Deserialize, Serialize};

use crate::toolhub::ToolRuntimeKind;

fn default_true() -> bool {
    true
}

fn default_forge_workflow_key() -> String {
    "builtin-tool-forge".to_string()
}

/// 项目级 ToolHub 治理策略（对应 `toolhub_policies` 表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolHubGovernancePolicy {
    /// 测试与独立审校全绿后是否自动发布入 ToolHub（默认 `false`，需人工发布确认）。
    #[serde(default)]
    pub auto_publish_on_green: bool,
    /// 是否默认启用计划审核人工关口（默认 `true`）。
    #[serde(default = "default_true")]
    pub require_plan_approval: bool,
    /// 是否允许制作与运行 WASM 组件工具（默认 `true`）。
    #[serde(default = "default_true")]
    pub allow_wasm: bool,
    /// 是否允许制作声明出站域名的网络工具（默认 `true`）。
    #[serde(default = "default_true")]
    pub allow_network_tools: bool,
    /// 项目默认独立造工具工作流 key（默认 `builtin-tool-forge`）。
    #[serde(default = "default_forge_workflow_key")]
    pub default_forge_workflow_key: String,
}

impl Default for ToolHubGovernancePolicy {
    fn default() -> Self {
        Self {
            auto_publish_on_green: false,
            require_plan_approval: true,
            allow_wasm: true,
            allow_network_tools: true,
            default_forge_workflow_key: default_forge_workflow_key(),
        }
    }
}

/// 单条工具验证测试用例结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolTestCaseResult {
    pub name: String,
    pub passed: bool,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `toolhub_verify` 产出的确定性工具验证报告。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolVerificationReport {
    pub tool_key: String,
    pub version: String,
    pub runtime_kind: ToolRuntimeKind,
    pub passed: bool,
    pub passed_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub security_checks: Vec<String>,
    #[serde(default)]
    pub cases: Vec<ToolTestCaseResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
}
