# flow-storage AGENTS.md

> **何时读我**：新增数据表或仓储、改 Lease 认领/事件广播/Artifact 存取，或排查 api 与 worker 双进程状态协调问题时，读本篇。

## 层定位

L2 存储，PostgreSQL 唯一持久层：api 与 worker **各自直连同一个库、共享本 crate 协调状态**，两者之间禁止任何 HTTP 回调（根篇红线 1）。本 crate 不含业务判定，领域规则归 `flow-domain`。

## 装配与导航

- **`PgStorage` 是唯一装配点**：所有仓储经其访问器获取（`users()` … `sandboxes()`），新仓储必须在 `PgStorage` 上加访问器，禁止调用方自行构造 Repo。
- 仓储模块在 `repos/`（按领域域一文件）；配套导出 `EventBus`（`event_bus.rs` + 多路复用监听中心 `event_bus_hub.rs`）、`ArtifactBlobStore` / `LocalFsBlobStore`（`blob_store.rs`）、预留接口 `ReservedS3BlobStore`（`blob_store_s3.rs`，零外部 DB 接入）与 `StorageConfig`。

## 本地契约与同步点

- **表结构变更三件同轮**：`migrations/NNN_描述.sql` + `repos/` 新模块 + `PgStorage` 访问器同一轮提交；禁止启动时隐式迁移（根篇红线 3）。
- **Lease 认领分散在仓储内**：`repos/runs.rs`、`repos/runs_ops.rs`、`repos/sandboxes.rs` 各自实现租约认领与心跳口径，api 与 worker 靠它互不踩踏——改认领条件时三处必须一起核对。
- **事件先落库再广播**：`PgEventBus` 先写 `run_events`（含脱敏）再 `pg_notify`，共享多路复用 `PgListenerHub` 转发唤醒通道；新增实时事件必须沿用该次序，否则消费方可能读到空状态。
- Artifact 默认落 `./data/artifacts`（`LocalFsBlobStore`），路径经各二进制 `--artifacts-dir` / 环境变量覆盖。

## 禁止事项

1. 不在本 crate 写 RBAC/图校验/加解密等领域逻辑（归 `flow-domain`）。
2. 不从仓储直接发 HTTP 或回调 `flow-api`。
3. 不绕过 `PgStorage` 在业务代码里手拼 SQL。

## 验证

按根篇「常用开发与验证命令」选跑：纯仓储单元逻辑 `make pr`；涉及 SQL/租约/事件改动 `make dev-db && make main`（集成套件覆盖全链路）。
