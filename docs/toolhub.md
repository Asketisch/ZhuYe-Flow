# 内置 ToolHub 与动态能力扩展（Tool-Forge）

<p align="center">
  <b>中文</b> · <a href="toolhub.en.md">English</a>
</p>

## 1. 设计目标

在实际工作流执行过程中，Agent 常会遇到静态预设能力不足的场景：例如需要针对某类结构化数据进行确定性校验、将多源信息动态组装为规范报告，或封装一段可复用的外部 API 调用。

`ZhuYe-Flow` 通过 **独立造工具工作流（`builtin-tool-forge`）+ 内置 ToolHub 工具中心** 形成完整闭环：

1. **优先复用**：Agent 执行期可通过内置 `toolhub_search` 工具检索团队已发布的稳定工具，避免重复造轮子；
2. **结构化能力请求**：若确无现成工具，Agent（或工作流管理 Agent）调用 `request_capability_extension`（或通过 Web / MCP 提交工单）发起结构化能力需求；
3. **独立工作流治理**：平台按内置蓝图 `builtin-tool-forge` 启动独立 Run，依次执行「需求审核与查重 → 方案规划 → 人工方案审批 → 沙箱实现 → 确定性测试（`toolhub_verify`）→ 独立代码审校 → 人工发布确认 → 原子入库（`toolhub_publish`）」；
4. **双模式衔接与热加载续跑**：
   - **`wait_and_resume`**：原工作流挂起为 `waiting_capability`；造工具发布成功后，Worker 自动将新工具热加载进原 Run 快照并唤醒续跑（若造工具失败/被拒，自动平滑回退为人工审批 `waiting_approval`，杜绝永久挂起）；
   - **`async`**：不阻塞原 Run，后台异步研发并沉淀入 ToolHub 供后续工作流直接复用。

## 2. 支持的五种工具运行时形态

| 运行时（`runtime.kind`） | 典型用途 | 安全边界 |
|---|---|---|
| `script` | Python / Shell / Node 确定性脚本（JSON stdin → stdout） | 在工作流关联沙箱内执行，显式超时、最小环境变量注入 |
| `http_template` | 声明式 HTTP 请求模板 + Vault 密钥 | 严格 `minijinja` 渲染 + `allowed_domains` 域名白名单 + SSRF/DNS Pinning + 禁重定向 |
| `composite` | 多步骤 ToolHub 编排 + Jinja2 动态内容组装器 | 按拓扑顺序执行步骤，严格模式模板校验，输出结构化内容与组装文档 |
| `wasm` | 进程内 WASI 组件（基于上游只读 `zhuye-wasm`） | `LocalFsBlobStore` 持久化 + 强制 SHA-256 摘要校验 + 域名白名单隔离 |
| `mcp_adapter` | 复用/封装已有 `McpServerSpec` 工具能力 | 继承 MCP Server 作用域与凭据边界 |

## 3. 工作流启用动态能力扩展

在工作流 TOML 中配置 `[capability_policy]` 并在节点或角色上绑定已有工具：

```toml
[capability_policy]
enabled = true
default_mode = "wait_and_resume"
allow_auto_trigger = true
max_requests_per_run = 2
forge_workflow_key = "builtin-tool-forge"

[[nodes]]
id = "analyze"
title = "数据分析与简报组装"
kind = "agent"
toolhub_tools = ["json-schema-validator", "markdown-brief-assembler"]
```

## 4. 项目级治理策略与审批开关

默认启用 **双人工审批关口**（方案审核 + 发布确认），项目管理员可在 Web「知识与市场 → ToolHub 工具中心 → 项目工具治理策略」或通过 `PUT /api/v1/projects/{id}/toolhub-policy` 调整：

- `require_plan_approval`：是否需要人工审批工具设计方案（默认 `true`）；
- `auto_publish_on_green`：沙箱测试与独立审校全绿后是否自动跳过终审直接发布（默认 `false`）；
- `allow_wasm` / `allow_network_tools`：按项目安全等级控制是否允许 WASM 或外网 HTTP 模板工具；
- `default_forge_workflow_key`：支持基于 `extends = "builtin-tool-forge"` 派生项目定制版造工具工作流。

## 5. 常用命令与接口

- 导入内置蓝图与种子工具（含 `builtin-tool-forge`、`tool-*` 角色与 `templates/tools/*.toml`）：
  ```bash
  zhuye-flow migrate
  zhuye-flow seed-blueprints
  ```
- 控制面 REST：`/api/v1/toolhub/tools`、`/api/v1/toolhub/validate`、`/api/v1/projects/{id}/toolhub-policy`、`/api/v1/capability-requests`
- MCP 网关工具：`list_toolhub`、`get_toolhub_tool`、`request_tool_forge`、`list_capability_requests`
