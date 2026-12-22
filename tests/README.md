# ZhuYe-Flow 测试说明

本仓库复用 `ZhuYe-Family` 统一测试调度契约（`tests/runner.py` + `tests/test_registry.py`）。

## 常用门禁与端到端命令

```bash
python3 tests/runner.py list
python3 tests/runner.py run --suite pr        # PR 门禁（静态审查 + 后端单测/Clippy + Web 单测）
python3 tests/runner.py run --suite smoke     # 快速冒烟
python3 tests/runner.py run --suite main      # 主干集成与安全门禁（需 PostgreSQL）
python3 tests/runner.py run --suite e2e       # Fake LLM 全链路端到端套件（S1–S12）
python3 tests/runner.py run --suite e2e-split # 分离 api + worker 双进程端到端套件
make e2e                                      # 使用隔离 Docker PG 17 运行全场景 E2E（S1–S12）
make e2e-split                                # 分离双进程模式运行全场景 E2E
make e2e-web                                  # 后端 E2E + Playwright 真实浏览器 Web UI E2E
```

## 伪装 LLM 端到端测试体系（`tests/e2e/`）

端到端测试套件完全离线运行，不消耗任何外部模型额度：

| 路径 | 用途 |
|---|---|
| `tests/e2e/fake_llm_server.py` | 多协议伪装 LLM HTTP 服务（OpenAI `/v1/chat/completions` & `/v1/responses`、Anthropic `/v1/messages`、Ollama `/api/chat`），支持 SSE/NDJSON 流式、`tool_calls` 多轮工具回路与 `/_mock/*` 规则编排 |
| `tests/e2e/test_fake_llm_server.py` | 伪装 LLM 服务端自测单元测试 |
| `tests/e2e/fake_external_cli.py` | 模拟 `claude` / `codex` 外部 CLI 执行器，配合真实 `flow-gate-mcp` stdio 与伪装 LLM 验证环境隔离沙箱 |
| `tests/e2e/lib/` | 零三方依赖共享基础设施：`client.py`（HTTP/SSE/RFC6455 WS 客户端）、`context.py`（轮询/发布触发/CLI 夹具）、`registry.py`（声明式 DAG 依赖解析与标签筛选）、`reporter.py`（JSON/JUnit/Markdown 报告与失败诊断导出） |
| `tests/e2e/scenarios/` | 按业务域拆分的独立场景模块（S1–S12） |
| `tests/e2e/e2e_suite.py` | 模块化 CLI 编排入口（支持 `--scenario`、`--tag`、`--list-scenarios`、`--report-dir`） |
| `tests/e2e/test_e2e_harness.py` | 依赖拓扑解析、标签筛选、报告生成与诊断脱敏的离线单元测试（自动纳入 `static` 层） |
| `tests/e2e/run_e2e.sh` | 一键托管脚本：隔离或复用 PG 17、构建产物、启动伪装 LLM 与 `zhuye-flow all` / `--split` 双进程、运行后端场景与可选 Playwright Web UI E2E，并自动清理现场 |
| `tests/e2e/web/` | 独立 `@playwright/test` 浏览器 E2E 子套件（不污染 `web/package.json`，默认通过 `channel: "chrome"` 复用本机 Chrome，CI 可设 `E2E_BROWSER_CHANNEL=chromium`） |

### 后端场景矩阵（S1–S12）

| 场景 | 标签 | 依赖 | 覆盖链路 |
|---|---|---|---|
| `S1_health_and_web_bundle` | `core, smoke` | - | `/healthz`、OpenAPI 清单与 Vite 静态前端托管 |
| `S2_auth_rbac_and_git_repo` | `core, smoke` | - | 注册/刷新/PAT、非成员 `403` 越权拦截、Host Trust、本地 Git 校验与项目凭据 |
| `S3_zhuye_native_openai_multi_turn` | `core, llm` | S2 | 真实 `ZhuYeNativeHarness` 4 轮 OpenAI SSE 工具闭环、Role/Rule/KB 注入、Preview 与 AI Eval |
| `S4_multi_protocol_anthropic_ollama` | `core, llm` | S2 | Anthropic `/v1/messages` SSE 与 Ollama `/api/chat` NDJSON 多协议路由 |
| `S5_rework_approval_reject_finally` | `core, interactive` | S2 | 跨节点返工环、人工审批驳回/放行与 `finally_nodes` 收尾产物 |
| `S6_external_cli_and_gate_mcp` | `core, extcli` | S2 | 外部 CLI Harness 沙箱执行、加密凭据透传与 `flow-gate-mcp` stdio 桥接 |
| `S7_persistent_sandbox_ide` | `platform` | S2 | 常驻沙盒生命周期（创建/就绪/读写/Exec/Reset/删除） |
| `S8_collab_ops_runner_mcp_cli` | `platform` | S2, S3 | Issue 派发/MR、调度/Webhook/Bot/Room、市场/AI 工作台、Runner/MCP/CLI |
| `S9_self_loop_route_join_cancel` | `core, control` | S2 | Agent 内部自纠错循环、RouteLabel 分支/Join 汇合与运行取消 |
| `S10_interactive_dag_controls` | `core, interactive` | S2 | 静态/动态断点、结构化表单校验、`promote_to_var`、`variables_patch`、`jump-targets` + `RollbackGit` 回滚与 `pause_mode=immediate` |
| `S11_manager_agent_buffered_reports` | `core, manager` | S2 | 工作流级管理 Agent 与双态缓冲汇报（真实 `ZhuYeNativeHarness` → Fake LLM）：正常零唤醒、静态 `OnFailure` 优先、`retry_node` 自愈 + `trigger_workflow` 串联下游、预算耗尽护栏 |
| `S12_pricing_endpoint_ws_subflow` | `platform` | S2, S3 | 模型费率卡与成本报告、Deploy as API 命名端点、WebSocket 事件流与游标重置、`SubFlow` 嵌套 + `ArtifactPointer` 路由 |

### 常用调试命令与报告输出

```bash
# 列出全部已注册场景与依赖关系
python3 tests/e2e/e2e_suite.py --list-scenarios

# 仅调试指定场景（自动补齐前置依赖）或按标签筛选
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --scenario S10_interactive_dag_controls,S11_manager_agent_buffered_reports
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --tag manager

# 仅运行 Playwright Web UI E2E（首次需 pnpm --dir tests/e2e/web install）
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --web-only
```

每次运行默认输出到 `.test-results/e2e/<RUN_ID>/`（可通过 `--report-dir` 指定）：
- `e2e_report.json`（schema `zhuye-e2e-report/1`）
- `junit.xml`（兼容 CI JUnit 报告解析）
- `summary.md`（Markdown 表格摘要）
- `diagnostics/`（仅失败时生成：`fake_llm_requests.json` 与已脱敏 `failure_context.json`）
- `web-report/`（运行 Playwright 时生成 HTML 与 JUnit 报告，失败附带截图与 Trace）

所有日常 `unit`/`pr`/`main` 测试默认在 `ZHUYE_MODEL=mock` 下离线运行；`e2e` 套件会显式清除 `ZHUYE_MODEL=mock`，将请求真实打向本地 `fake_llm_server.py`。
