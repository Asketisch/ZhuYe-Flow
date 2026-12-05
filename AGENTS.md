# ZhuYe-Flow 协作开发规范

> 本文件面向在本仓库内工作的所有贡献者与 AI 协作代理。遵循渐进式披露原则：全局红线与结构导航在本文件声明，具体模块细节沉淀在对应目录文档中。

## 项目概览

**ZhuYe-Flow** 是 `ZhuYe-Family` 家族的团队级 Task 与 Agent 协作工作流平台：
- **后端控制面与执行面**：Rust 1.89+（Edition 2024），按 L0–L5 五层组织 Workspace；
- **核心 Agent 引擎**：通过 `zhuye-agent/` 只读 git submodule 进程内原生嵌入 `zhuye` crate，同时通过 `AgentHarness` 抽象支持离线 `mock` 与外部 Harness 扩展；
- **团队存储与协调**：PostgreSQL 17（显式 SQL 迁移 + Lease 任务认领 + `LISTEN/NOTIFY` 实时广播）；
- **Web 前台**：React 19 + TypeScript + Vite + React Flow（画布与 TOML 双向编排、实时观测与审批，以及沙箱、运维中心、Issue 协作、知识市场等平台页面）。

## AGENTS.md 体系导航

本体系按**渐进式披露**组织：根篇常驻上下文，以下子篇按需下钻，系统级说明在 `docs/`。**修改某目录代码前，先读该目录的 `AGENTS.md`（若有）；无子篇的 crate 以本篇为准。**

| 想了解什么 | 读哪篇 |
|---|---|
| REST/SSE/WS 路由、认证与 RBAC、MCP 网关 | [crates/apps/flow-api/](crates/apps/flow-api/AGENTS.md) |
| 仓储、Lease 认领、事件总线与 Artifact 存储 | [crates/storage/flow-storage/](crates/storage/flow-storage/AGENTS.md) |
| DAG 调度、沙箱与工作区执行、引擎测试落点 | [crates/runtime/flow-engine/](crates/runtime/flow-engine/AGENTS.md) |
| 前台页面、API 客户端分层与 i18n | [web/](web/AGENTS.md) |
| 门禁套件构成与四层选集 | [tests/README.md](tests/README.md)（外链） |
| 系统架构说明 | [docs/architecture.md](docs/architecture.md) |

## Workspace 分层与 Crate 导航

| 层级 | Crate | 职责 |
|---|---|---|
| L0 契约 | `crates/protocol/flow-protocol` | `WorkflowIr` / `NodeSpec` / `EdgeCondition` / `GateResult` / `FlowEvent` |
| L1 领域 | `crates/domain/flow-domain` | RBAC 判定、图拓扑与受控返工环校验、`extends` 继承合并、`minijinja` 严格渲染、密钥加解密与脱敏 |
| L2 存储 | `crates/storage/flow-storage` | PostgreSQL 领域 Repos、分布式 Lease 认领、`EventBus`、`ArtifactBlobStore` |
| L3 执行原语 | `crates/runtime/flow-harness` | `AgentHarness` Trait、`ZhuYeNativeHarness`（嵌入 `zhuye-agent`）、`MockHarness` |
| L3 节点库 | `crates/runtime/flow-nodes` | `NodeExecutor` Trait 与注册表（Task / Agent / Control 节点） |
| L4 调度引擎 | `crates/runtime/flow-engine` | 持久化 DAG 调度、条件路由/汇合、人工审批挂起、返工、`finally_nodes`、沙箱生命周期、工作区（Git/文件）操作与预览归档 |
| L5 应用层 | `crates/apps/flow-api` | Axum 控制面（REST + SSE/WS + MCP 网关 + 静态资源托管） |
| L5 应用层 | `crates/apps/flow-worker` | 无状态执行面守护进程（Lease 心跳与并发执行池、Run 后评估与通知推送） |
| L5 统一入口 | `crates/apps/zhuye-flow` | 统一二进制（`api` / `worker` / `all` / `migrate` / `seed-blueprints` / `validate` / `exec` / `mcp` / `runner`） |
| L5 门禁桥接 | `crates/apps/flow-gate-mcp` | 外部 Agent CLI 专用轻量 stdio MCP 服务（零反向 HTTP） |
| 上游引擎 | `zhuye-agent/` | **只读 git submodule**（跟踪 `ZhuYe` `main` 分支） |

## 架构红线（不可妥协）

1. **严禁控制面与执行面逆向或环形依赖**：
   - `flow-api` **严禁**依赖 `flow-engine`、`flow-nodes` 或 `flow-harness`；
   - `flow-worker` **严禁**依赖 `flow-api`，亦不得通过 HTTP 反向回调 API；两边共享 `flow-domain` 与 `flow-storage` 直连 PostgreSQL 协调状态。
2. **只读消费 `zhuye-agent/` 子模块**：
   - **禁止**在本仓库内直接修改 `zhuye-agent/crates/**`；任何核心引擎改动须先在 `ZhuYe` 仓库合入，再在本仓库执行 `git submodule update --remote zhuye-agent` 同步指针与 `Cargo.toml` 镜像。
   - 由于 Cargo 不支持嵌套 workspace，`zhuye-agent/` **禁止**列入 `workspace.members`，且根 `Cargo.toml` 必须完整镜像上游引用的 `[workspace.dependencies]`、`[workspace.package]` 字段与 `[workspace.lints.clippy]` 宽松清单。
3. **显式数据库迁移**：禁止在启动代码中内联隐式生产数据迁移或自动 seed，所有表结构变更集中在 `migrations/NNN_描述.sql`。
4. **模板严格模式**：所有模板渲染必须启用严格未定义变量检查，禁止未渲染占位符静默透传至下游节点。

## 编码与文档纪律

- **注释与提交一律中文**：所有 Rust 行注释（`//`）、文档注释（`///` / `//!`）与 commit message（`type(scope): 描述`）必须使用中文；用户可见界面文案与日志按需支持中英文。
- **单文件行数上限**：自有 `.rs` 文件（含测试）严格 **≤ 500 行**，超限须按职责拆分模块。
- **双语对外文档**：`README.md` 与 `docs/` 下的架构及用户文档均以 `.md` + `.en.md` 成对维护，顶部使用 `<p align="center">` HTML 切换条同步。
- **领域语义独立性**：本仓库所有代码、注释、文档、配置与模板须保持 `ZhuYe-Flow` 自身领域语义完全独立，禁止引入外部参考系统或历史原型系统的专有名称与路径引用。
- **离线验证优先**：日常测试套件必须通过 `MockHarness` 与 `ZHUYE_MODEL=mock` 离线闭环运行，严禁依赖外部付费 LLM 才能通过常规门禁。

## 改动同步映射（改代码前对表）

| 代码改动 | 同步更新 |
|---|---|
| `flow-protocol` 公开类型变更 | `flow-api` 路由出入参与 `web/src/types/` 三端核对 |
| `flow-api` 路由出入参变更 | `web/src/api/client*.ts` 对应调用 + `crates/apps/zhuye-flow/tests/` e2e |
| 迁移 / 新增数据表 | `migrations/NNN_描述.sql` + `repos/` 模块 + `PgStorage` 访问器，三件同轮（见 [flow-storage 篇](crates/storage/flow-storage/AGENTS.md)） |
| 沙箱驱动 / 工作区行为变更 | [flow-engine 篇](crates/runtime/flow-engine/AGENTS.md) + `Dockerfile.sandbox` 镜像工具链核对 |
| 新增 / 移除 crate 或顶层目录 | 本篇 Crate 导航表 |
| 其它变更 | 审查最近祖先 `AGENTS.md` |

## 常用开发与验证命令

```bash
make check          # 全 workspace 编译检查
make clippy         # 全 workspace 严格 lint 检查
make test           # 运行全部 Rust 单元测试
make pr             # 运行 PR 门禁（静态审查 + 单元 + 前端校验）
make main           # 主干全量门禁（需 dev-db：增加集成与安全套件）
make e2e            # 全场景端到端（伪装 LLM HTTP 服务 + 隔离 PG）
make dev-db         # 启动本地开发用 PostgreSQL
make run-all        # 单进程一体化启动 API + Worker
```
