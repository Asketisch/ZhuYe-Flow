//! 可复用资产目录契约：Agent Role、Hook、Skill 与 MCP Server 规格定义。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 角色绑定的生命周期钩子。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentHookSpec {
    /// 钩子标识。
    pub id: String,
    /// 钩子名称。
    pub name: String,
    /// 触发阶段：`session_start` | `pre_tool_use` | `post_tool_use` | `stop`。
    pub event: String,
    /// 工具或目标匹配模式。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// 脚本语言：`shell` | `python`。
    pub language: String,
    /// 脚本正文。
    pub script: String,
    /// 超时秒数。
    #[serde(default = "default_hook_timeout")]
    pub timeout_secs: u64,
}

fn default_hook_timeout() -> u64 {
    60
}

/// MCP 传输方式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "snake_case")]
pub enum McpTransport {
    /// 本地子进程标准输入输出。
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// Streamable HTTP 远端服务。
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

/// 平台注册的 MCP Server 规格。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSpec {
    /// 唯一键。
    pub key: String,
    /// 展示名。
    pub name: String,
    /// 传输配置。
    #[serde(flatten)]
    pub transport: McpTransport,
}

/// 技能包目录引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSpec {
    /// 技能唯一键。
    pub key: String,
    /// 展示名称。
    pub name: String,
    /// 技能说明或 Markdown 正文。
    #[serde(default)]
    pub content: String,
}

/// 可复用的 Agent 角色定义（与具体工作流节点解耦）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRoleSpec {
    /// 角色唯一键（例如 `backend-implementer` / `independent-reviewer`）。
    pub key: String,
    /// 角色展示名称。
    pub name: String,
    /// 角色职责描述。
    #[serde(default)]
    pub description: String,
    /// 核心提示词模板。
    #[serde(default)]
    pub prompt: String,
    /// 绑定规则列表。
    #[serde(default)]
    pub rules: Vec<String>,
    /// 绑定技能键列表。
    #[serde(default)]
    pub skills: Vec<String>,
    /// 绑定 MCP Server 键列表。
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// 工具白名单（空表示不限）。
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// 工具黑名单。
    #[serde(default)]
    pub denied_tools: Vec<String>,
    /// 是否强制只读模式（自动移除写操作工具）。
    #[serde(default)]
    pub readonly: bool,
    /// 默认执行的 Harness 标识（默认 `zhuye`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_harness: Option<String>,
    /// 默认模型规格。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// 默认思考强度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// 角色级生命周期 Hooks。
    #[serde(default)]
    pub hooks: Vec<AgentHookSpec>,
}
