//! Agent 节点独立运行时环境与能力集合（Skills / Tools / MCP / Plugins / Sandbox）契约。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::sandbox_ext::SandboxOverridePatch;

/// 节点或运行时配置覆盖上层资产列表（Skills / MCP / Rules / Tools）的合并语义。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetMergeMode {
    /// 继承上层配置（若本层字段为空则直接沿用上层；默认）。
    #[default]
    Inherit,
    /// 在上层基础上增量合并去重。
    Extend,
    /// 完全替换上层清单（即使本层为空也清空）。
    Replace,
}

impl AssetMergeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Extend => "extend",
            Self::Replace => "replace",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "inherit" => Some(Self::Inherit),
            "extend" => Some(Self::Extend),
            "replace" => Some(Self::Replace),
            _ => None,
        }
    }
}

/// 可复用的 Agent 节点运行时环境配置模板（独立于角色 Prompt 管理）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentRuntimeProfileSpec {
    /// 唯一键名（项目/平台作用域内唯一）。
    pub key: String,
    /// 展示名称。
    pub name: String,
    /// 用途说明。
    #[serde(default)]
    pub description: String,
    /// 可选：默认执行 Harness。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// 可选：默认模型标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 可选：默认推理强度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// 可选：默认只读模式覆盖。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
    /// 绑定的技能 key 清单。
    #[serde(default)]
    pub skills: Vec<String>,
    /// 技能列表合并模式（默认 `inherit`）。
    #[serde(default)]
    pub skills_mode: AssetMergeMode,
    /// 绑定的 MCP Server key 清单。
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// MCP 列表合并模式。
    #[serde(default)]
    pub mcp_mode: AssetMergeMode,
    /// 绑定的规则 key 清单。
    #[serde(default)]
    pub rules: Vec<String>,
    /// 规则列表合并模式。
    #[serde(default)]
    pub rules_mode: AssetMergeMode,
    /// 工具白名单。
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// 工具黑名单。
    #[serde(default)]
    pub denied_tools: Vec<String>,
    /// 工具策略合并模式。
    #[serde(default)]
    pub tool_policy_mode: AssetMergeMode,
    /// 显式启用的原生插件名清单。
    #[serde(default)]
    pub enabled_plugins: Vec<String>,
    /// 显式禁用的原生插件名清单。
    #[serde(default)]
    pub disabled_plugins: Vec<String>,
    /// 绑定的 ToolHub 工具选择器列表。
    #[serde(default)]
    pub toolhub_tools: Vec<String>,
    /// 可选：沙箱配置覆写补丁（用于按节点隔离镜像、驱动、网络白名单与资源配额）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxOverridePatch>,
    /// 可选：非敏感普通环境变量默认值。
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// 挂在 `NodeKind::Agent` 上的扁平节点级运行时与能力覆盖字段。
///
/// 通过 `#[serde(flatten)]` 保持 TOML / JSON 中字段平铺（与 `role_ref` 同级），
/// 同时避免在 Rust 字面量中散落十余个重复默认字段。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNodeRuntimeOverride {
    /// 引用的 `AgentRuntimeProfile` 键名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_profile_ref: Option<String>,
    /// 节点级技能覆写清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub skills_mode: AssetMergeMode,
    /// 节点级 MCP Server 覆写清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<String>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub mcp_mode: AssetMergeMode,
    /// 节点级规则覆写清单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub rules_mode: AssetMergeMode,
    /// 节点级工具白名单覆写。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
    /// 节点级工具黑名单覆写。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub tool_policy_mode: AssetMergeMode,
    /// 节点级显式启用插件列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_plugins: Vec<String>,
    /// 节点级显式禁用插件列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_plugins: Vec<String>,
    /// 节点级只读开关覆写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
}

fn is_inherit(mode: &AssetMergeMode) -> bool {
    *mode == AssetMergeMode::Inherit
}

impl AgentNodeRuntimeOverride {
    /// 判断是否未声明任何节点级运行时/能力覆盖。
    pub fn is_empty(&self) -> bool {
        self.runtime_profile_ref.is_none()
            && self.skills.is_empty()
            && self.skills_mode == AssetMergeMode::Inherit
            && self.mcp_servers.is_empty()
            && self.mcp_mode == AssetMergeMode::Inherit
            && self.rules.is_empty()
            && self.rules_mode == AssetMergeMode::Inherit
            && self.allowed_tools.is_empty()
            && self.denied_tools.is_empty()
            && self.tool_policy_mode == AssetMergeMode::Inherit
            && self.enabled_plugins.is_empty()
            && self.disabled_plugins.is_empty()
            && self.readonly.is_none()
    }
}
