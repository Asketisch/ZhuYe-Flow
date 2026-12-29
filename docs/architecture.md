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
2. **只读子模块集成**：通过 `zhuye-agent/` Git Submodule 进程内原生消费 `ZhuYe` 引擎与 `zhuye-sandbox` 沙箱（已同步至上游 `v0.1.33+` / `cf32c7a05cd5c02c6dab9880339392fa83f6d35e`），所有上游去 `zhuye-` 前缀的 crate 路径、`[workspace.dependencies]` 与 `[workspace.lints]` 在根 `Cargo.toml` 集中镜像。后续升级上游子模块时须同步核对根 `Cargo.toml` 依赖镜像。
3. **显式数据库变更**：全部表结构变更集中在 `migrations/001..026_*.sql`（涵盖沙箱环境模板、容器事件与控制台会话帧表、`runs.sandbox_overrides`、节点遥测/阶段耗时/上下文回执、事件追踪扩展、`node_steers` 引导队列表、`toolhub_*` / `capability_requests`、分诊队列与结构化澄清卡片、Cycles/Modules/Relations/Views、反向引用与活动时间线、Pin Data 与 Checkpoint/Fork 血缘、认领漏斗及 `026_security_constraints_and_indexes.sql` 安全约束与索引等），仅在显式调用 `zhuye-flow migrate` 时持咨询锁执行；内置角色、规则、种子工具与 SOP 蓝图（含 `builtin-tool-forge`）通过 `zhuye-flow seed-blueprints` 显式导入。
4. **双模式沙盒、全链路容器执行与默认 fail-closed 宿主机隔离**：工作流支持 `ephemeral` 与 `persistent` 双模式，采用「工作流级 → Run 级 → 节点级」三层覆盖与配置哈希漂移检测。`flow-worker` 独占 `/var/run/docker.sock`（控制面 `runtime-api` 镜像为非 root 且不含 Docker CLI）；容器内 `flow-sandbox-exec`（无 DB / 无主密钥）经 stdin 收配置、stdout 流 JSONL（外部 CLI 走 `0600` `--env-file`）。脚本、Hooks 与 stdio MCP 默认禁止在未沙箱宿主机进程执行（仅本地离线测试可显式设置 `ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1`）。
5. **工作流级管理 Agent 与默认大节点可观测视图**：无论是否启用 `WorkflowIr.manager`，Run 详情页默认呈现**大节点执行进度总览**；控制面内置 `/livez`、DB 就绪探针 `/readyz` 与 Prometheus `/metrics`，并支持项目级实时变更流 `GET /api/v1/projects/{id}/events`（复用 `PgListenerHub` 多路复用 `LISTEN/NOTIFY`）。
6. **跨面工作区协同、Docker 控制台与远程执行机平面**：`flow-api` 通过 PostgreSQL `workspace_ops` 队列与 `sandbox_console_*` + `LISTEN/NOTIFY` 帧中继调度 Worker 完成 Docker 运行时探针、脱敏 Inspect、历史/实时日志 SSE、资源采样、交互式终端 WebSocket 以及在线文件编辑与 Diff；Web 会话采用 `HttpOnly; SameSite=Lax` Cookie（CLI/MCP/Runner 保留 Bearer/PAT），站点预览强制 `sandbox` CSP + `nosniff`；控制面唯一规范 MCP 网关入口为 `POST /mcp`。
7. **内置 ToolHub 与动态能力扩展（Tool-Forge）**：支持 `script` / `http_template` / `composite` / `mcp_adapter` / `wasm`（进程内复用只读上游 `zhuye-wasm`）五种可复用工具形态；支持 `toolhub_search` 查重与 `request_capability_extension` 触发独立造工具工作流 `builtin-tool-forge`（`wait_and_resume` / `async` 双模式）。详见 [toolhub.md](toolhub.md)。
8. **基于 RSI 的全栈自迭代演进蓝图（规划中）**：覆盖 L0 不可变冻结锚点与真实沙箱回放、L1 平台资产灰度自迭代、L2 工作流拓扑调优及 L3 跨仓代码库自举 PR 闭环，明确不可自修改安全宪法边界。详见 [rsi-self-iteration.md](rsi-self-iteration.md)。
