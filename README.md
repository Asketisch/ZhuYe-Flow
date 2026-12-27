# ZhuYe-Flow

<p align="center">
  <b>中文</b> · <a href="README.en.md">English</a>
</p>

**ZhuYe-Flow** 是 `ZhuYe-Family` 家族中的团队级 Task 与 AI Agent 协作工作流平台，面向 **确定性 Task 与 AI Agent 自由搭配** 的工程研发与通用自动化场景构建。

## 核心特性

- **Task × Agent 自由混搭**：统一 `WorkflowIr` 中间表示，将确定性任务（Shell / HTTP / Git / Artifact / Transform）、AI Agent（进程内原生 `ZhuYe`、离线 `Mock` 与 10 种主流外部 CLI：`claude-code` / `codex` / `cursor` / `opencode` / `codebuddy` / `kimi-code` / `deepseek` / `pi` / `antigravity` / `zcode`）以及控制节点（人工审批关口 / `SubFlow` / `Join` / `finally_nodes` 收尾）自由编排为 DAG。
- **工作流级管理 Agent（Manager Agent）与双态缓冲汇报**：在 `WorkflowIr.manager`（Studio 工作流设置）中可选启用默认只读的内嵌监督者。节点正常完成、条件跳过或已命中静态 `OnFailure` 补偿边时仅向 `node_reports.jsonl` 缓存追加脱敏摘要（权威副本落 `ArtifactBlobStore`，只读镜像落 `.zhuye_flow_scratch/_manager/`），**零额外 LLM 激活**；仅在无静态补偿边的节点失败（且自身重试/自纠错耗尽）或主流程结束时携带历史日志缓存唤醒，分别执行故障恢复（`retry_node` / `jump_to` / `pass_node` / `ask_human` / `fail_run`）或终态复盘与下游联动（`complete` / `trigger_workflow` / `ask_human` / 可选 `jump_to`），并受 `max_interventions`、`on_exhausted` 与 `on_manager_error` 护栏约束；Run 详情页提供专属「管理 Agent」观测标签页，支持查看介入决策时间线与下载 `node_reports.jsonl`。
- **AI 对话工作台与协同协作室**：主机器人流式对话面板支持 `@role` / `@workflow` / `@repository` 上下文引用、模型与思考强度切换、`Auto / Confirm / Plan` 权限提案审批、随对话派发工作流与右侧工作区 IDE 联动，以及项目级多人协作室（Rooms）。
- **知识库连接器、MCP 市场与 SkillHub 商店**：支持只读连接 WeKnora / Obsidian / Notion / 思源笔记 / 飞书 / 本地知识库与探活检索，并在执行期自动注入上下文；内置 MCP 官方工具市场与 SkillHub 技能商店支持一键安装到项目。
- **远程执行机（Runners）、通知机器人与 AI 定时任务**：提供一次性绑定码与 `zhuye-flow runner` 远程执行机守护进程（上报可用 CLI 与心跳）、企微/飞书/钉钉/Webhook 通知机器人（HMAC 验签与投递日志）、AI 直达定时任务（`ai_prompt` 与 5x Cron 预览）及共享定时模板市场。
- **静态站点预览、Run AI 质量评估与 RSI 自我进化**：通过 `[metadata.preview]` 在 Run 成功后自动归档静态前端产物并提供在线 SPA 预览托管；Worker/API 内置六维度质量评估与一键采纳规则沉淀，并支持 RSI 诊断提案的 `回放 Replay → 灰度 Canary → 发布 Release / 回滚 Rollback` 闭环。
- **个人访问令牌（`zf_pat_`）、业务域治理与 stdio MCP 桥接**：支持 PAT 生成/揭示/吊销、个人 Git SSH/HTTP 与 GitHub 连接、业务域分类与 P50/P95 工程交付效率报表、项目软归档恢复与入组申请审批；支持 `POST /mcp` Streamable HTTP 与本地命令行 `zhuye-flow mcp` stdio 代理，Web 端内置 `⌘K` 全局命令面板与四步快速接入向导。
- **画布与 TOML 双向同步**：React 19 + `@xyflow/react` 可视化编排器与 TOML 定义（含 `extends` 多级继承与增量覆写）无损互转，支持自动排版、节点/边删除与条件编辑、历史修订回滚、发布与全量 Preflight 预检。
- **原生嵌入 `ZhuYe` 引擎与全量资产注入**：通过 `zhuye-agent/` 子模块进程内嵌入运行，按优先级注入 `Rules` 规则、多文件 `Skills` 技能目录及 stdio/Streamable HTTP `MCP Servers` 工具桥接（支持 JSON 批量导入与在线 `Probe` 探针），并结合 `zhuye-sandbox` 沙箱与 `zhuye-sanitize` 密钥脱敏。
- **外部 CLI 严格隔离**：通过私有 `HOME`（含 MCP/Rules/Skills 完整下发）、宿主环境清洗、Docker `docker exec` 沙箱执行与轻量 stdio `flow-gate-mcp` 完成外部 Agent CLI 驱动，严禁反向回调控制面。
- **Git 仓库绑定与自动工作分支**：支持项目级 Git 仓库注册与连通性验证、Run 启动前自动 `fetch` 并切出独立 `work_branch`、非交互式临时凭据注入（`GIT_ASKPASS` / `GIT_SSH_COMMAND`）及增强 `GitExecutor`（clone/fetch/pull/push/merge/log/worktree）。
- **双模式沙盒环境（常驻 + 即用即销毁）**：支持**常驻沙盒**（`persistent`，跨 Run 保留工作区、依赖缓存与容器状态，支持启动/停止/重置/销毁）与**即用即销毁沙盒**（`ephemeral`，每次 Run 独立建置，支持从常驻沙盒 CoW 写时复制母版派生，Run 成功或取消后自动销毁回收，失败时暂留工作区支持排障放行）。
- **工作区远程协同 IDE 与精细运行控制**：控制面与 Worker 基于 PostgreSQL `workspace_ops` 异步协同队列实现工作区文件浏览、SHA-256 乐观锁编辑、全文搜索、Git Diff/Log 查看与沙箱命令终端（`exec`），并支持 Run 长轮询 `wait`、失败节点手动 `pass`、节点原地 `retry` / `rerun-from`、人工接管前产物提前归档、`logs.txt` 导出与产物内联预览。
- **团队协同、需求看板、分析统计与 MCP 网关**：平台/项目双层 RBAC、需求工作项（Issues）追踪与一键派发、AES-256-GCM 三级加密凭据保险箱、PostgreSQL 17 分布式 Lease 调度、Cron 启停与立即触发、`POST /mcp` 控制面 Streamable HTTP MCP 网关、分析大盘与「待我确认」乐观锁审批收件箱。

## 快速开始

```bash
# 1. 拉取含子模块的完整源码
git clone --recursive <repo-url>
cd ZhuYe-Flow

# 2. 启动 PostgreSQL 17、构建 Web 静态资源、执行显式迁移与导入内置 SOP
make dev-db
cargo run -p zhuye-flow -- migrate
cargo run -p zhuye-flow -- seed-blueprints
pnpm --dir web install && pnpm --dir web build

# 3. 启动一体化服务（API + Worker + Web UI，默认监听 8090 端口）
cargo run -p zhuye-flow -- all --static-dir web/dist
```

打开浏览器访问 `http://localhost:8090`。出于安全默认原则，`ZHUYE_FLOW_ALLOW_SIGNUP` 默认为 `false`；首次部署请执行 `zhuye-flow bootstrap-admin` 创建初始平台管理员账号（`platform_admin`）。

### 容器化团队部署

使用一键部署脚本（自动生成权限 `0600` 的 `.env`、构建非特权控制面与执行面镜像、执行迁移并导入内置蓝图）：

```bash
./deploy.sh build        # 一键构建 Docker 镜像（api / worker / sandbox）
./deploy.sh start        # 一键启动（若缺镜像自动构建，并执行迁移与蓝图导入）
./deploy.sh status       # 查看服务状态与 /readyz 健康探活
./deploy.sh stop         # 一键停止服务容器（加 --clean 同时清理数据卷与镜像）
```

或按需手动分步执行：

```bash
cp .env.example .env
# 编辑 .env 填入强随机 POSTGRES_PASSWORD / ZHUYE_FLOW_MASTER_KEY / ZHUYE_FLOW_JWT_SECRET
docker compose build api worker
docker compose up -d postgres
docker compose run --rm migrate
docker compose run --rm api zhuye-flow seed-blueprints --templates-dir /app/templates
docker compose up -d api worker
```

## 内置通用 SOP 蓝图（`templates/sops/`）

- `generic-sandbox-demo.toml`：免 API Key 平台验收演练（即用即销毁沙盒 + 脚本产物 + 人工审批 + 返工）
- `generic-persistent-sandbox-demo.toml`：常驻沙盒跨 Run 持久化工作区与缓存演练
- `generic-product-spec.toml`：通用产品需求分析与架构设计 SOP
- `generic-backend-delivery.toml`：通用后端编码、确定性门禁自纠错与独立只读审校 SOP
- `generic-frontend-delivery.toml`：通用前端实现、类型/单测校验与交互验收 SOP
- `generic-bugfix.toml`：通用缺陷复现定位、修复回归与 QA 验证 SOP
- `builtin-tool-forge.toml`：独立造工具与回归验证工作流（配合 ToolHub 动态能力扩展）

## 验证与门禁

```bash
make check                                      # 全 workspace 编译检查
make clippy                                     # 严格 Clippy（-D warnings）
make test                                       # 全量单元测试（离线 mock 模式）
python3 tests/runner.py run --suite pr          # PR 门禁（静态 + 单测 + 前端）
python3 tests/runner.py run --suite main        # 主干集成与安全门禁（需 dev-db）
python3 tests/runner.py run --suite release     # 发布校验（Compose + SOP 校验 + 构建）
```

## 文档

- [系统架构详解](docs/architecture.md) · [Architecture (EN)](docs/architecture.en.md)
- [ToolHub 与动态能力扩展](docs/toolhub.md) · [ToolHub (EN)](docs/toolhub.en.md)
- [AI 协作与开发规范](AGENTS.md)

## 许可

本项目采用 [Apache-2.0](LICENSE) 开源协议。
