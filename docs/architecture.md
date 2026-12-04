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
3. **显式数据库变更**：全部表结构变更集中在 `migrations/001..005_*.sql`，仅在显式调用 `zhuye-flow migrate` 时持咨询锁执行；内置 SOP 与角色蓝图通过 `zhuye-flow seed-blueprints` 显式导入。
4. **外部 CLI 沙箱与门禁桥接**：驱动 `claude-code`、`codex`、`cursor`、`opencode` 时使用节点级临时私有 `HOME`、`env_clear()` 剥离宿主密钥，仅通过 stdio `flow-gate-mcp` 将 `GateResult` 原子写入隔离临时文件。
5. **Web 前台工程结构**：`web/` 基于 React 19 + Vite 6 + TypeScript + `@xyflow/react` 构建，实现 Warm Graphite 深浅双主题、中英文切换、画布 ↔ TOML 双向编辑、SSE 实时追踪与团队审批管理。
