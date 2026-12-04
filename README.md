# ZhuYe-Flow

<p align="center">
  <b>中文</b> · <a href="README.en.md">English</a>
</p>

**ZhuYe-Flow** 是 `ZhuYe-Family` 家族中的团队级 Task 与 AI Agent 协作工作流平台，面向 **确定性 Task 与 AI Agent 自由搭配** 的工程研发与通用自动化场景构建。

## 核心特性

- **Task × Agent 自由混搭**：统一 `WorkflowIr` 中间表示，将确定性任务（Shell / HTTP / Git / Artifact / Transform）、AI Agent（进程内原生 `ZhuYe`、离线 `Mock` 与外部 CLI：`claude-code` / `codex` / `cursor` / `opencode`）以及控制节点（人工审批关口 / `SubFlow` / `Join` / `finally_nodes` 收尾）自由编排为 DAG。
- **画布与 TOML 双向同步**：React 19 + `@xyflow/react` 可视化编排器与 TOML 定义（含 `extends` 多级继承与增量覆写）无损互转，支持启动前 Preflight 检查。
- **原生嵌入 `ZhuYe` 引擎**：通过 `zhuye-agent/` 子模块进程内嵌入运行，直接注入 `submit_gate_result` 与 `workflow_get_var` 宿主工具，复用 `zhuye-sandbox` 沙箱与 `zhuye-sanitize` 密钥脱敏。
- **外部 CLI 严格隔离**：通过私有 `HOME`、宿主环境清洗与轻量 stdio `flow-gate-mcp` 完成外部 Agent CLI 驱动，严禁反向回调控制面。
- **团队级多用户与安全隔离**：平台/项目双层 RBAC、AES-256-GCM 三级加密凭据保险箱（个人/项目/平台）、PostgreSQL 17 分布式 Lease 调度、`LISTEN/NOTIFY` 实时 SSE 事件流与「待我确认」乐观锁审批收件箱。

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

打开浏览器访问 `http://localhost:8090`，首位注册账号将自动成为平台管理员（`platform_admin`）。

### 容器化团队部署

```bash
cp .env.example .env
docker compose build
docker compose up -d postgres
docker compose run --rm api zhuye-flow migrate
docker compose run --rm api zhuye-flow seed-blueprints
docker compose up -d api worker
```

## 内置通用 SOP 蓝图（`templates/sops/`）

- `generic-sandbox-demo.toml`：免 API Key 平台验收演练（脚本产物 + 人工审批 + 返工）
- `generic-product-spec.toml`：通用产品需求分析与架构设计 SOP
- `generic-backend-delivery.toml`：通用后端编码、确定性门禁自纠错与独立只读审校 SOP
- `generic-frontend-delivery.toml`：通用前端实现、类型/单测校验与交互验收 SOP
- `generic-bugfix.toml`：通用缺陷复现定位、修复回归与 QA 验证 SOP

## 验证与门禁

```bash
make check                                      # 全 workspace 编译检查
make test                                       # 全量单元测试（离线 mock 模式）
python3 tests/runner.py run --suite pr          # PR 门禁（静态 + 单测 + 前端）
python3 tests/runner.py run --suite main        # 主干集成与安全门禁（需 dev-db）
python3 tests/runner.py run --suite release     # 发布校验（Compose + SOP 校验 + 构建）
```

## 文档

- [系统架构详解](docs/architecture.md) · [Architecture (EN)](docs/architecture.en.md)
- [AI 协作与开发规范](AGENTS.md)

## 许可

本项目采用 [Apache-2.0](LICENSE) 开源协议。
