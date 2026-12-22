# ZhuYe-Flow 系统架构详解

<p align="center">
  <b>中文</b> · <a href="architecture.en.md">English</a>
</p>

## 1. 分层架构总览

`ZhuYe-Flow` 采用 Rust 1.89+（Edition 2024）构建，后端严格遵循自上而下的 5 层依赖边界（L0–L5）：

| 层级 | Crate | 核心职责 |
|---|---|---|
| **L0 契约层** | `flow-protocol` | 统一中间表示 `WorkflowIr`、节点类型 `NodeKind`、边条件 `EdgeCondition`、结构化门禁 `GateResult` 与事件信封 `FlowEvent` |
| **L1 领域层** | `flow-domain` | 无 IO 纯业务逻辑：双层 RBAC、DAG 校验与受控返工环预算、`extends` 继承合并、`minijinja` 严格模式渲染、AES-256-GCM 凭据保险箱与脱敏 |
| **L2 存储层** | `flow-storage` | PostgreSQL 17 领域仓储（`tokio-postgres` + `deadpool-postgres`）、`FOR UPDATE SKIP LOCKED` Lease 认领、`PgEventBus`（`LISTEN/NOTIFY`）与 `LocalFsBlobStore` |
| **L3 运行时原语** | `flow-harness`, `flow-nodes` | `AgentHarness` 注册中心（`ZhuYeNativeHarness` + `MockHarness` + `ExternalCliHarness`）与 `NodeExecutor` 执行器矩阵（Shell / HTTP / Git / Artifact / Transform / Agent / Join） |
| **L4 调度引擎** | `flow-engine` | 持久化 DAG 推进器：断点水合恢复、并发分支、条件路由/跳过、审批挂起与恢复、`reject_to` 子图重置及过期产物 `stale` 标记、`finally_nodes` 收尾 |
| **L5 应用进程** | `flow-api`, `flow-worker`, `zhuye-flow`, `flow-gate-mcp` | Axum 控制面（REST + SSE + 静态前台托管）、无状态执行池守护进程（Lease 心跳 + Cron 调度）、统一入口 CLI 与外部 CLI 专用 stdio MCP 门禁进程 |

## 2. 关键架构约束与安全边界

1. **控制面与执行面彻底解耦**：`flow-api` 严禁依赖 `flow-engine`、`flow-nodes` 或 `flow-harness`；`flow-worker` 与 `flow-gate-mcp` 严禁依赖 `flow-api` 且禁止反向 HTTP 回调，状态同步一律经由 PostgreSQL（`flow-storage`）或本地文件完成。
2. **只读子模块集成**：通过 `zhuye-agent/` Git Submodule 进程内原生消费 `ZhuYe` 引擎与 `zhuye-sandbox` 沙箱，所有上游 `[workspace.dependencies]` 与 `[workspace.lints]` 在根 `Cargo.toml` 集中镜像。
3. **显式数据库变更**：全部表结构变更集中在 `migrations/001..013_*.sql`（新增个人偏好与 Git/PAT/主机信任、业务域与入组审批、知识库连接器、静态产物预览、通知机器人、协同协作室、远程 Runners、AI 工作台会话、AI 定时任务市场、Run 评估与 RSI 进化表、模型费率、运行端点、全节点交互控制及管理 Agent 介入记录表），仅在显式调用 `zhuye-flow migrate` 时持咨询锁执行；内置角色、规则与 SOP 蓝图通过 `zhuye-flow seed-blueprints` 显式导入。
4. **双模式沙盒、Git 工作流准备与 12 执行器矩阵**：工作流支持 `ephemeral`（即用即销毁，支持从常驻沙盒 CoW 克隆母版并在成功/取消后自动摧毁，失败时暂留以便查看 Diff 或原地 `retry`/`pass`/`rerun-from`）与 `persistent`（常驻沙盒，跨 Run 复用目录与容器，支持随时浏览文件/终端）；覆盖原生 `ZhuYe`、离线 `Mock` 与 10 种主流外部 CLI，并在独立私有 `HOME`、`env_clear()` 与 Docker 容器边界下安全隔离执行。
5. **工作流级管理 Agent 与双态缓冲汇报**：在 `WorkflowIr.manager` 中可选启用内嵌监督者。节点正常完成（或条件跳过、已命中静态 `OnFailure` 补偿边）时仅脱敏追加 `node_reports.jsonl` 日志缓存（权威副本落 `ArtifactBlobStore`，只读镜像落 `.zhuye_flow_scratch/_manager/`），**零额外 LLM 激活**；仅在无静态补偿边的节点失败（且自身重试/自纠错耗尽）或工作流主流程结束时，携带历史缓存日志激活管理 Agent，分别执行故障恢复（`retry_node` / `jump_to` / `pass_node` / `ask_human` / `fail_run`）或终态复盘（`complete` / `trigger_workflow` / `ask_human` / 可选 `jump_to`）。
6. **跨面工作区协同、MCP 生态与远程执行机平面**：`flow-api` 通过 PostgreSQL `workspace_ops` 队列调度 Worker 完成在线文件编辑（SHA-256 乐观锁）、Diff/Log 与 `exec`，同时在 `/mcp` 提供覆盖工作台/知识库/市场/Runners/评估/治理的工具网关，并通过 `zhuye-flow mcp` 与 `zhuye-flow runner` CLI 支持本地 stdio MCP 桥接与远程节点接入；`web/` 涵盖 AI 对话工作台、统计与业务域交付趋势图、需求澄清与 MR 追踪、流程画布、知识与市场、Runners 与 RSI 进化工作台、个人密钥治理以及 `⌘K` 全局命令面板。
