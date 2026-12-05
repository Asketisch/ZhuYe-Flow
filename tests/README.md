# ZhuYe-Flow 测试说明

本仓库复用 `ZhuYe-Family` 统一测试调度契约（`tests/runner.py` + `tests/test_registry.py`）。

## 常用门禁与端到端命令

```bash
python3 tests/runner.py list
python3 tests/runner.py run --suite pr       # PR 门禁（静态审查 + 后端单测/Clippy + Web 单测）
python3 tests/runner.py run --suite smoke    # 快速冒烟
python3 tests/runner.py run --suite main     # 主干集成与安全门禁（需 PostgreSQL）
python3 tests/runner.py run --suite e2e      # Fake LLM 全链路端到端套件
make e2e                                     # 使用隔离 Docker PostgreSQL 运行全场景 E2E
```

## 伪装 LLM 端到端测试体系（`tests/e2e/`）

端到端测试套件完全离线运行，不消耗任何外部模型额度：

| 文件 | 用途 |
|---|---|
| `tests/e2e/fake_llm_server.py` | 多协议伪装 LLM HTTP 服务（OpenAI `/v1/chat/completions` & `/v1/responses`、Anthropic `/v1/messages`、Ollama `/api/chat`），支持 SSE/NDJSON 流式、`tool_calls` 多轮工具回路与 `/_mock/*` 规则编排 |
| `tests/e2e/test_fake_llm_server.py` | 伪装 LLM 服务端自测单元测试 |
| `tests/e2e/fake_external_cli.py` | 模拟 `claude` / `codex` 外部 CLI 执行器，配合真实 `flow-gate-mcp` stdio 与伪装 LLM 验证环境隔离沙箱 |
| `tests/e2e/e2e_suite.py` | 全场景端到端校验（S1 服务与静态前端包、S2 认证/RBAC/Git、S3 原生 ZhuYe 4 轮工具闭环、S4 Anthropic+Ollama 多协议、S5 返工/审批/Finally、S6 外部 CLI + MCP Gate、S7 常驻沙盒、S8 协作/运维/Runner/AI 工作台/MCP/CLI、S9 Agent 内部自纠错循环 + 条件路由 + Join + Cancel） |
| `tests/e2e/run_e2e.sh` | 一键编排脚本，自动拉起隔离或复用 PostgreSQL、构建前后端产物、启动伪装 LLM 与 `zhuye-flow all`（或 `--split` 分离运行 `api` + `worker` 双进程）并自动清理（支持 `--isolated-pg`、`--split`、`--skip-build`、`--skip-web-build`、`--scenario <name>`） |

所有日常 `unit`/`pr`/`main` 测试默认在 `ZHUYE_MODEL=mock` 下离线运行；`e2e` 套件则会显式清除 `ZHUYE_MODEL=mock`，将请求真实打向本地 `fake_llm_server.py`。
