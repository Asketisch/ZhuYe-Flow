# flow-api AGENTS.md

> **何时读我**：新增/修改 REST 路由、SSE/WS 实时端点、认证与 RBAC、静态资源托管，或排查接口权限与跨面依赖问题时，读本篇。

## 层定位

L5 控制面（Axum），只做协议适配与编排入口：**严禁依赖 `flow-engine`、`flow-nodes`、`flow-harness`**（根篇红线 1，`tests/run_all.sh static` 的架构边界检查强制此约束）。业务规则下沉 `flow-domain`，数据访问只经 `flow-storage` 的 `PgStorage`。

## 路由挂载结构

- **核心路由链**直接写在 `src/lib.rs`（`ApiConfig` / `AppState` 亦在此定义）；**平台扩展路由**统一经 `src/router_ext.rs` 的 `mount_extended_routes` 挂载——该文件的存在动机就是让 `lib.rs` 守住 500 行上限，新增路由先判断挂哪条链，勿继续膨胀 `lib.rs`。
- SSE/WS 实时端点位于 `routes/run_control.rs`、`routes/catalog.rs`、`routes/assistant.rs`。

## 路由模块导航（按功能分组）

| 分组 | 模块（`src/routes/`） |
|---|---|
| Run 生命周期与协作 | `runs` `run_control` `approvals` `ops` `previews_issues` |
| 目录资产与凭据 | `catalog` `assets_extra` `credentials` `projects` |
| 平台扩展（个人/治理/市场/Issue/Runner 等） | `account_settings` `analytics` `assistant` `assistant_drafts` `bots_rooms` `eval_evolution` `governance` `issues` `knowledge_markets` `mcp_tools_ext` `runners` `schedules_ext` |
| 执行基建 | `mcp_gateway` `repositories` `sandboxes` `workspace` |

> `routes/` 已超 20 个平铺文件：新增模块时沿既有分组就近落位；目录按功能拆子目录的重组提案另行审批（见根篇），未批准前保持平铺。

## 本地契约与同步点

- **认证三件套**：Argon2id 口令 + JWT 会话 + `zf_pat_` 前缀 API Token，统一在 `src/auth.rs`；请求侧用 `AuthUser` 提取器取身份与平台角色，项目级权限经 `flow_domain::check_project_permission` 判定——新端点必须挂认证提取器，不得裸露。
- **出入参契约类型定义在 `flow-protocol`**：改路由出入参先改协议层，再同步前端 `web/src/api/client*.ts` 与 `web/src/types/flow*.ts`，最后补 `crates/apps/zhuye-flow/tests/` 下的 e2e（`http_sse_worker_e2e` / `foundational_api_mcp_e2e` / `full_parity_e2e`）。
- **MCP 网关双端同轮**：外部 Agent 经本 crate `/mcp` HTTP 网关接入，CLI 侧配套 `zhuye-flow mcp` stdio 代理；改网关协议时两端必须同一轮变更。

## 禁止事项

1. 不依赖执行面三 crate（engine/nodes/harness），不直接写 SQL——一律走 `PgStorage` 仓储。
2. 不在路由处理器内实现领域算法（模板渲染/图校验/加解密），调用 `flow-domain`。
3. 不绕过 `AppState` 自建数据库连接池或自管密钥。

## 验证

按根篇「常用开发与验证命令」选跑：路由改动至少 `make pr`；涉及持久化行为时 `make dev-db && make main`。
