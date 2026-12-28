# External Agent CLI Offline Probe Recipes

<p align="center">
  <a href="provider-probes.md">中文</a> · <b>English</b>
</p>

This guide documents how to verify external CLI protocol behavior **in isolated temporary directories with zero paid tokens** before modifying adapters under `crates/runtime/flow-harness/src/external/` or diagnosing upstream regressions.

## General Isolation Rules

1. Always use a fresh temporary `HOME` / config directory so host credentials remain untouched; remove it after probing.
2. Clear nested host environment variables that alter child CLI behavior:
   ```bash
   env -u CLAUDECODE -u CLAUDE_CODE_ENTRYPOINT -u CLAUDE_CONFIG_DIR -u CODEX_INTERNAL_ORIGIN <cli> ...
   ```
3. Point the CLI at a local mock HTTP/SSE endpoint to validate request payloads, tool schemas, and streaming parsers without spending account quota.
4. When an upstream CLI release breaks startup or protocol compatibility, block it in [`provider-cli-blocklist.json`](../provider-cli-blocklist.json) (emergency override: `ZHUYE_FLOW_ALLOW_BLOCKED_CLI=1`).

## Provider-Specific Probes

### Claude Code
- Isolated config: set `CLAUDE_CONFIG_DIR` to an empty temporary directory (`HOME` alone may not isolate Keychain items on all OSes).
- Mock API: point `ANTHROPIC_BASE_URL` at a local SSE server returning a `tool_use` chunk to exercise `flow-gate-mcp` callbacks and stream normalization.
- Slow TTFT triage: compare `user` vs. the subsequent `api-request` timestamp in session JSONL to separate hook/MCP startup latency from model latency.

### Codex
- Schema source of truth: run `codex app-server generate-json-schema --out <tmp>` rather than guessing App Server field shapes.
- Isolation: set `CODEX_HOME=<tmp>` before running handshake tests.

### Gemini CLI / Antigravity / OpenCode / ACP
- Use isolated `HOME` and XDG directories with a local mock gateway to inspect declared `tools` and stream termination events.
- Stream parsers must tolerate unknown ACP `session/update` fields without aborting the session.

## Blocklist & Recovery Procedure

1. Reproduce with an A/B run comparing two CLI versions against the same mock endpoint before blaming an upstream release.
2. Add the exact version (e.g., `"0.174.2"`) or version prefix under `blocked.<provider_id>` in `provider-cli-blocklist.json`.
3. The scheduled `.github/workflows/cli-canary.yml` workflow verifies parser and compatibility contracts continuously and flags repeated failures.
