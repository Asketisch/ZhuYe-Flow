# flow-engine AGENTS.md

> **何时读我**：改 DAG 调度/条件路由/审批挂起/返工/恢复、沙箱生命周期、工作区准备与操作，或排查 Run 卡死与状态不一致时，读本篇。

## 层定位

L4 持久化调度引擎，执行面核心。**全仓只有执行面二进制（`flow-worker`、`zhuye-flow`）允许依赖本 crate**；`flow-api` 依赖它即违反根篇红线 1。执行能力经 `EngineConfig` 注入：`harnesses: Arc<HarnessRegistry>`（flow-harness）与 `nodes: Arc<NodeRegistry>`（flow-nodes）两条线缺一不可。

## 模块导航

| 分组 | 模块 | 职责 |
|---|---|---|
| 调度与状态 | `scheduler` `node_exec` `state` `step` | 持久化 DAG 调度、节点执行、状态推进 |
| 管理 Agent | `report_cache` `manager_agent` `manager_helpers` `manager_actions` | 双态节点汇报 JSONL 缓冲、故障/终态监督激活与决策落地 |
| 流控 | `resume` `rework` `subflow` | 断点恢复、受控返工环、子流程 |
| 能力扩展与 ToolHub | `capability_forge` `toolhub_publish` `toolhub_metrics_hook` | 动态能力扩展触发、独立造工具编排、`toolhub_publish`/`toolhub_bind`、运行指标上报与热加载唤醒 |
| 沙箱 | `sandbox` `sandbox_driver` `sandbox_pool` `sandbox_gvisor` `sandbox_docker_fallback` `sandbox_reclaim` `sandbox_admission` `sandbox_tiered` `sandbox_reconcile` | 双模式与按需节点槽位池、四级快照（`Hot`/`Frozen`/`Snapshot`/`Detached`）、gVisor `runsc` 与 Docker 温层降级、PSI 回收与准入驱逐 |
| 工作区 | `workspace_fs` `workspace_git` `workspace_ops` `git_prep` | 工作区文件 / Git 准备与操作 |
| 归档 | `preview_archive` | Run 预览归档 |

## 本地契约与同步点

- **测试落点按命名分流**：`tests/*_pg.rs` 为 PostgreSQL 集成测试（读 `DATABASE_URL`，默认连 `make dev-db` 的本地库），`tests/*_unit.rs` 必须全离线（`ZHUYE_MODEL=mock`）；新行为先落 unit 用例，持久化语义再补 pg 用例。
- **沙箱镜像契约**：沙箱执行依赖 `Dockerfile.sandbox` 构建的镜像（compose 中 `zhuye-flow-sandbox`），改驱动实现时核对镜像内工具链仍满足。
- 改调度/恢复/沙箱语义时，同步 `tests/engine_pg_integration.rs`、`tests/sandbox_lifecycle_pg.rs` 等既有 pg 用例的断言口径。

## 禁止事项

1. 不依赖 `flow-api`（执行面禁止反向依赖控制面）。
2. 不绕过 `NodeRegistry` 注册表直接调用 harness 执行节点。

## 验证

按根篇「常用开发与验证命令」选跑：单元行为 `make pr`；持久化/沙箱/工作区语义改动 `make dev-db && make main`（集成套件含引擎全链路）。
