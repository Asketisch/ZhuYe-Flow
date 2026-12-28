# 外部 Agent CLI 离线探测配方

<p align="center">
  <b>中文</b> · <a href="provider-probes.en.md">English</a>
</p>

本文记录在更新 `ZhuYe-Flow` 的外部 CLI 适配器（`crates/runtime/flow-harness/src/external/`）或排查协议回归前，如何在**隔离临时目录、零付费 Token** 的条件下核验各 CLI 真实行为。

## 通用隔离原则

1. 始终使用新建的临时 `HOME` / 配置目录，绝不污染宿主机已登录凭据；测试结束后清理临时目录。
2. 清除会干扰子 CLI 启动行为的嵌套宿主环境变量：
   ```bash
   env -u CLAUDECODE -u CLAUDE_CODE_ENTRYPOINT -u CLAUDE_CONFIG_DIR -u CODEX_INTERNAL_ORIGIN <cli> ...
   ```
3. 通过本地伪造 HTTP/SSE 端点验证请求体、工具 Schema 与流式输出解析，避免依赖外部账号额度。
4. 若上游 CLI 某版本出现已知崩溃或协议回归，优先在仓库根 [`provider-cli-blocklist.json`](../provider-cli-blocklist.json) 中拉黑该版本（应急放行环境变量：`ZHUYE_FLOW_ALLOW_BLOCKED_CLI=1`）。

## 各 CLI 常用离线探测

### Claude Code
- 隔离配置：设置 `CLAUDE_CONFIG_DIR` 指向空临时目录（仅覆盖 `HOME` 在部分系统上不足以隔离 Keychain 键）。
- 伪造端点：将 `ANTHROPIC_BASE_URL` 指向本地 SSE 服务，返回单条 `tool_use` 块即可核验门禁 MCP 回调与流式归一化。
- 首字延迟排查：比较会话 JSONL 中 `user` 与紧邻 `api-request` 时间戳，判断耗时是在钩子/MCP 建连阶段还是模型响应阶段。

### Codex
- 协议真源：禁止猜测 App Server JSON 契约，直接执行 `codex app-server generate-json-schema --out <tmp>` 核对 Schema。
- 隔离目录：设置 `CODEX_HOME=<tmp>` 后再执行握手测试。

### Gemini CLI / Antigravity / OpenCode / ACP
- 通用原则：使用独立 `HOME` 与 XDG 目录，将模型网关 URL 指向本地伪造服务，核验 `tools` 声明与流式事件终止码。
- ACP 未知扩展：流解析器必须容忍未知 `session/update` 通知字段而不中断整条会话。

## 故障版本拉黑与恢复流程

1. 先用两个 CLI 版本 + 相同伪造端点做 A/B 复现，确认是上游版本回归而非环境/网络问题。
2. 在 `provider-cli-blocklist.json` 的 `blocked.<provider_id>` 数组添加精确版本号（如 `"0.174.2"`）或前缀。
3. CI 定时金丝雀 `.github/workflows/cli-canary.yml` 会持续验证最新解析器契约并在连续两次失败后告警。
