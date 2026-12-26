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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSpec {
    /// 技能唯一键。
    pub key: String,
    /// 展示名称。
    pub name: String,
    /// 技能说明或主 `SKILL.md` Markdown 正文。
    #[serde(default)]
    pub content: String,
    /// 附带的多文件相对路径及内容映射（如 `scripts/check.sh`、`references/guide.md`）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

/// 可复用工程规则资产（按优先级注入 Agent 提示词与角色约束）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSpec {
    /// 规则唯一键。
    pub key: String,
    /// 规则展示名称。
    pub name: String,
    /// 规则说明。
    #[serde(default)]
    pub description: String,
    /// 规则约束正文。
    #[serde(default)]
    pub content: String,
    /// 注入优先级（数值越大越靠前，默认 100）。
    #[serde(default = "default_rule_priority")]
    pub priority: i32,
    /// 是否跨项目只读共享。
    #[serde(default)]
    pub shared: bool,
}

fn default_rule_priority() -> i32 {
    100
}

/// 项目关联 Git 代码仓库规格。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositorySpec {
    /// 仓库标识（新建时可省略，由存储层分配 UUID）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<uuid::Uuid>,
    /// 所属项目 ID。
    pub project_id: uuid::Uuid,
    /// 仓库名称（在项目内唯一，同时作为多仓库检出子目录名）。
    pub name: String,
    /// 远端克隆地址（支持 `https://`、`ssh://`、`git@...` 或本地路径）。
    pub repo_url: String,
    /// 默认基准分支（如 `main`）。
    #[serde(default = "default_repo_branch")]
    pub default_branch: String,
    /// 自动创建工作分支时的前缀（如 `flow/`）。
    #[serde(default = "default_work_branch_prefix")]
    pub work_branch_prefix: String,
    /// 可选绑定的凭据 ID（用于 HTTPS 令牌或 SSH 私钥鉴权）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<uuid::Uuid>,
    /// 可选本地镜像或预置路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

fn default_repo_branch() -> String {
    "main".to_string()
}

fn default_work_branch_prefix() -> String {
    "flow/".to_string()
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
    /// 绑定内置 ToolHub 工具选择器列表（支持 `key`、`key@ver`、`tag:<tag>`、`*`）。
    #[serde(default)]
    pub toolhub_tools: Vec<String>,
    /// 是否允许该角色在运行期间发起动态工具扩展需求。
    #[serde(default)]
    pub allow_dynamic_tool_request: bool,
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

/// 自定义外部 CLI Harness 配置规格（支持零改代码接入团队自研或新兴 Agent CLI）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomHarnessSpec {
    /// 执行器唯一标识（如 `aider` / `my-agent`）。
    pub id: String,
    /// 前端展示名称。
    pub display_name: String,
    /// 可执行文件名或绝对路径。
    pub binary: String,
    /// 参数模板列表（支持 `{{prompt}}`、`{{model}}`、`{{effort}}`、`{{mcp_config}}`、`{{workspace}}`、`{{resume_session_id}}`）。
    #[serde(default)]
    pub args_template: Vec<String>,
    /// 提示词投递方式：`arg`（默认）| `stdin` | `file`。
    #[serde(default = "default_prompt_mode")]
    pub prompt_mode: String,
    /// MCP 配置文件物化格式：`claude_json`（默认）| `codex_toml` | `opencode_json` | `none`。
    #[serde(default = "default_mcp_config_mode")]
    pub mcp_config_mode: String,
    /// 输出流解析格式：`generic_jsonl`（默认）| `claude_stream_json` | `codex_jsonl` | `plain_text`。
    #[serde(default = "default_stream_parser")]
    pub stream_parser: String,
    /// 可选：只读模式追加参数（如 `--read-only`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly_flag: Option<String>,
    /// 可选：模型参数标志（如 `--model`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_flag: Option<String>,
    /// 可选：推理强度参数标志（如 `--effort`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_flag: Option<String>,
    /// 所需 API Key / 凭据环境变量名提示列表。
    #[serde(default)]
    pub required_env_keys: Vec<String>,
    /// 推荐默认模型清单。
    #[serde(default)]
    pub default_models: Vec<String>,
}

fn default_prompt_mode() -> String {
    "arg".to_string()
}

fn default_mcp_config_mode() -> String {
    "claude_json".to_string()
}

fn default_stream_parser() -> String {
    "generic_jsonl".to_string()
}

/// 平台支持的执行器（Harness）目录——单一事实源。
///
/// `(id, 展示名, 是否进程内)`。flow-harness 的 `HarnessRegistry::with_defaults`
/// 按本清单注册适配器，两侧以单元测试锁定一致；新增执行器只改此处 +
/// 注册一处，路由/预检/目录全部派生。
pub const SUPPORTED_HARNESSES: &[(&str, &str, bool)] = &[
    ("zhuye", "ZhuYe 原生引擎", true),
    ("mock", "离线 Mock Harness", true),
    ("claude-code", "Claude Code CLI", false),
    ("codex", "Codex CLI", false),
    ("cursor", "Cursor Agent CLI", false),
    ("opencode", "OpenCode CLI", false),
    ("gemini-cli", "Gemini CLI", false),
    ("codebuddy", "CodeBuddy CLI", false),
    ("kimi-code", "Kimi Code CLI", false),
    ("deepseek", "DeepSeek CLI", false),
    ("pi", "Pi Coding Agent CLI", false),
    ("antigravity", "Antigravity CLI", false),
    ("zcode", "ZCode CLI", false),
    ("acp", "ACP 通用协议 Agent", false),
];

/// 支持的执行器标识集合（预检与目录派生用）。
pub fn supported_harness_keys() -> std::collections::BTreeSet<String> {
    SUPPORTED_HARNESSES
        .iter()
        .map(|(k, _, _)| (*k).to_string())
        .collect()
}
