# ZhuYe-Flow 测试说明

本仓库复用 `ZhuYe-Family` 统一测试调度契约（`tests/runner.py` + `tests/test_registry.py`）。

## 常用门禁与端到端命令

```bash
python3 tests/runner.py list
python3 tests/runner.py run --suite pr        # PR 门禁（静态审查 + 后端单测/Clippy + Web 单测）
python3 tests/runner.py run --suite smoke     # 快速冒烟
python3 tests/runner.py run --suite main      # 主干集成与安全门禁（需 PostgreSQL）
python3 tests/runner.py run --suite e2e            # Fake LLM 全链路端到端套件（S1–S23）
python3 tests/runner.py run --suite e2e-split      # 分离 api + worker 双进程端到端套件
python3 tests/runner.py run --suite e2e-faults     # LLM/引擎/外部 CLI/安全故障注入矩阵（collect-all）
python3 tests/runner.py run --suite e2e-exhaustive # 全量 S1–S23 + 双进程 split + Worker 混沌
make e2e                                           # 使用隔离 Docker PG 17 运行全场景 E2E
make e2e-split                                     # 分离双进程模式运行全场景 E2E
make e2e-faults                                    # 故障注入全矩阵（失败继续收集全部问题）
make e2e-exhaustive                                # 全量穷举 + split + SIGKILL 混沌 + 覆盖度矩阵
make e2e-web                                       # 后端 E2E + Playwright 真实浏览器 13 页面与故障态 E2E
```

## 伪装 LLM 端到端测试体系（`tests/e2e/`）

端到端测试套件完全离线运行，不消耗任何外部模型额度：

| 路径 | 用途 |
|---|---|
| `tests/e2e/fake_llm_server.py` | 多协议可编程故障注入 Fake LLM HTTP 服务（OpenAI `/v1/chat/completions` & `/v1/responses`、Anthropic `/v1/messages`、Google `/v1beta/models/*`、Ollama `/api/chat`），支持 `fault_sequence`、HTTP 4xx/5xx/429/529、流内错误帧、TCP 断连/RST、畸变载荷、慢滴挂死、畸形工具调用、SHA-256 `auth_fingerprint` 脱敏、`/_mock/http/{code}` 与 `/_mock/model-list-fault` |
| `tests/e2e/test_fake_llm_server.py` | 伪装 LLM 服务端与故障原语自测单元测试 |
| `tests/e2e/fake_external_cli.py` | 模拟 `claude` / `codex` 外部 CLI 执行器，配合真实 `flow-gate-mcp` stdio 与伪装 LLM 验证环境隔离沙箱 |
| `tests/e2e/lib/` | 零三方依赖共享基础设施：`client.py`（HTTP/SSE/RFC6455 WS 客户端）、`context.py`（轮询/发布触发/脱敏扫描）、`fault_catalog.py`（5 协议故障预设与错误帧）、`matrix.py`（确定性 Pairwise 组合生成器与 `collect_all` 子用例执行器）、`registry.py`（声明式 DAG 依赖解析）、`reporter.py`（JSON/JUnit/Markdown 报告与分场景诊断导出） |
| `tests/e2e/check_e2e_coverage.py` | 静态覆盖度守卫：扫描 `flow-protocol` 枚举、执行器、内置 SOP 与 `web/src/pages/` 生成 `coverage_matrix.md` |
| `tests/e2e/scenarios/` | 按业务域拆分的独立场景模块（S1–S24） |
| `tests/e2e/e2e_suite.py` | 模块化 CLI 编排入口（支持 `--scenario`、`--tag`、`--collect-all`、`--chaos-enabled`、`--list-scenarios`、`--report-dir`） |
| `tests/e2e/test_e2e_harness.py` | 依赖拓扑解析、Pairwise 覆盖、`collect_all`、报告生成与诊断脱敏的离线单元测试（自动纳入 `static` 层） |
| `tests/e2e/run_e2e.sh` | 一键托管脚本：隔离或复用 PG 17、构建产物、启动伪装 LLM 与 `zhuye-flow all` / `--split` 双进程、运行后端场景、生成覆盖度矩阵与可选 Playwright Web UI E2E，并自动清理现场 |
| `tests/e2e/web/` | 独立 `@playwright/test` 浏览器 E2E 子套件（W1–W5，覆盖全部 13 个页面、429/401 故障态 UX 与 Studio 负向校验） |

### 后端场景矩阵（S1–S24）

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
| `S11_manager_agent_buffered_reports` | `core, manager` | S2 | 工作流级管理 Agent 与双态缓冲汇报（真实 `ZhuYeNativeHarness` → Fake LLM） |
| `S12_pricing_endpoint_ws_subflow` | `platform` | S2, S3 | 模型费率卡与成本报告、Deploy as API 命名端点、WebSocket 事件流与游标重置、`SubFlow` 嵌套 + `ArtifactPointer` 路由 |
| `S13_llm_http_faults` | `llm, llm-faults, resilience` | S2 | 4 协议 Pairwise 瞬态 HTTP 恢复（429/408/5xx/529）、不可重试故障不空转、配额耗尽、`failure_reason` 与密钥脱敏 |
| `S14_llm_stream_protocol_faults` | `llm, llm-faults, resilience` | S2 | 多协议断流（before/after headers/mid_text/mid_tool_args/RST）、流内错误帧重置、畸变载荷、静默超时与取消断连 |
| `S15_llm_tool_semantic_faults` | `llm, llm-faults, resilience` | S2 | 非法 JSON 参数/缺失必填/未知工具/重复 call_id 自愈、SSTI 防二次渲染、非法门禁枚举与并行混合工具 |
| `S16_llm_failover_and_retry` | `llm, llm-faults, resilience` | S2 | 隔离 `zhuye-flow exec` 验证多凭据池冷却 Failover（保留多条目不被 env 覆写）与 OpenAI Responses API 流内错误恢复 |
| `S17_manager_agent_faults` | `manager, llm-faults, resilience` | S2 | 管理 Agent 全动作（`pass_node`/`fail_run`/`ask_human`/非法 `jump_to` 拦截）、自身 LLM 故障兜底与取消保护 |
| `S18_executors_and_routing_matrix` | `core, resilience` | S2 | 全量 Task 执行器（`http`/`git`/`artifact`/`transform`/`toolhub_*`）、`default` 兜底边、`all_success`/`any_success`、`fail_branch`/`default_value`/`allow_failure` |
| `S19_timeouts_backoff_and_cancel` | `resilience` | S2 | 指数退避重试恢复、自定义 `non_retryable_errors`、退避等待期间取消、硬超时与自纠错耗尽转人工 |
| `S20_chaos_worker_lease_concurrency` | `chaos, resilience` | S2 | 多 Worker 并发认领（`SKIP LOCKED`）、并发审批乐观锁冲突与 `--chaos` 下 `SIGKILL` 租约过期接管 |
| `S21_external_cli_and_mcp_faults` | `extcli, resilience, security` | S2 | 外部 CLI 上游 500 传播、宿主机密钥环境清洗与超时中止 |
| `S22_platform_domain_exhaustion` | `platform` | S2 | Executor Configs + 模型清单故障、Fork/Checkpoint/Steer、PM Roadmap/Triage、ToolHub、Evidence 与全部内置 SOP 校验 |
| `S23_security_boundaries_and_negative` | `security, resilience` | S2 | 非法 TOML/环/悬空边、严格模板未定义变量、路径穿越、伪造 JWT/PAT 与全出口脱敏扫描 |
| `S24_docker_sandbox_and_egress` | `docker` | S2 | 可选真实 Docker 沙箱与镜像缺失负向校验（仅 `--tag docker` 触发） |

### 常用调试命令与报告输出

```bash
# 列出全部已注册场景与依赖关系
python3 tests/e2e/e2e_suite.py --list-scenarios

# 查看静态枚举/执行器/SOP/前端页面覆盖度矩阵
python3 tests/e2e/check_e2e_coverage.py

# 仅调试故障注入矩阵并收集全部失败问题
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --collect-all --tag llm-faults

# 全量穷举（双进程 split + SIGKILL 混沌 + collect-all）
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --split --chaos --collect-all

# 仅运行 Playwright Web UI E2E（首次需 pnpm --dir tests/e2e/web install）
./tests/e2e/run_e2e.sh --isolated-pg --skip-build --skip-web-build --web-only
```

每次运行默认输出到 `.test-results/e2e/<RUN_ID>/`（可通过 `--report-dir` 指定）：
- `e2e_report.json`（schema `zhuye-e2e-report/1`，含失败子用例明细）
- `junit.xml`（兼容 CI JUnit 报告解析）
- `summary.md`（Markdown 表格摘要）
- `coverage_matrix.md` / `coverage_matrix.json`（静态枚举与页面覆盖度报告）
- `diagnostics/<scenario>/`（仅失败时分场景导出：`fake_llm_requests.json` 与已脱敏 `failure_context.json`）
- `web-report/`（运行 Playwright 时生成 HTML 与 JUnit 报告，失败附带截图与 Trace）

所有日常 `unit`/`pr`/`main` 测试默认在 `ZHUYE_MODEL=mock` 下离线运行；`e2e` 套件会显式清除 `ZHUYE_MODEL=mock`，将请求真实打向本地 `fake_llm_server.py`。
