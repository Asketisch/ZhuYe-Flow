# ZhuYe-Flow Architecture Overview

<p align="center">
  <a href="architecture.md">中文</a> · <b>English</b>
</p>

## 1. Layered Workspace Design

`ZhuYe-Flow` is built with Rust 1.89+ (Edition 2024) enforcing a strict top-down 5-layer dependency hierarchy (L0–L5):

| Layer | Crate(s) | Responsibility |
|---|---|---|
| **L0 Protocol** | `flow-protocol` | Unified `WorkflowIr`, `NodeKind`, `EdgeCondition`, `GateResult`, and `FlowEvent` envelope |
| **L1 Domain** | `flow-domain` | Pure business rules: dual-layer RBAC, DAG and bounded rework validation, `extends` inheritance merger, strict `minijinja` rendering, AES-256-GCM vault & redaction |
| **L2 Storage** | `flow-storage` | PostgreSQL 17 domain repositories, `FOR UPDATE SKIP LOCKED` work claiming, `PgEventBus` (`LISTEN/NOTIFY`), and `LocalFsBlobStore` |
| **L3 Runtime Primitives** | `flow-harness`, `flow-nodes` | `AgentHarness` registry (`ZhuYeNativeHarness`, `MockHarness`, `ExternalCliHarness`) and `NodeExecutor` registry (Shell / HTTP / Git / Artifact / Transform / Agent / Join) |
| **L4 Engine** | `flow-engine` | Durable DAG scheduler: crash/approval state hydration, concurrent branches, conditional routing/skipping, `reject_to` rework + artifact `stale` marking, and `finally_nodes` |
| **L5 Applications** | `flow-api`, `flow-worker`, `zhuye-flow`, `flow-gate-mcp` | Axum control plane (REST + SSE + static Web hosting), stateless worker daemon (fenced lease heartbeats + cron schedules), unified CLI, and stdio MCP gate bridge |

## 2. Core Invariants & Security Boundaries

1. **Strict Control-Plane / Data-Plane Separation**: `flow-api` never depends on `flow-engine`, `flow-nodes`, or `flow-harness`; `flow-worker` and `flow-gate-mcp` never depend on `flow-api` or issue reverse HTTP calls. Both coordinate exclusively via PostgreSQL (`flow-storage`) or isolated run-local files.
2. **Read-Only `zhuye-agent/` Submodule**: The core `ZhuYe` runtime and `zhuye-sandbox` execute in-process via `zhuye-agent/` with mirrored `[workspace.dependencies]` and `[workspace.lints]` in the root `Cargo.toml`.
3. **Explicit Schema Migrations & Seeding**: Schema changes live in `migrations/001..013_*.sql` (adding user Git/PAT/host-trust security, business domains & join requests, knowledge connectors, static preview sites, notification bots & team rooms, remote runners, AI workbench sessions, AI schedules & shared market, Run evaluation & RSI evolution tables, model pricing, run endpoints, interactive node controls, and workflow manager interventions) and apply only via `zhuye-flow migrate`; generic roles, rules, and SOP blueprints load explicitly via `zhuye-flow seed-blueprints`.
4. **Dual-Mode Sandboxes & 12-Executor Matrix**: Workflows support `ephemeral` (per-run provisioned, optional CoW seeding, auto-cleaned on success/cancel) and `persistent` sandboxes, executing safely across `ZhuYeNativeHarness`, `MockHarness`, and 10 isolated external CLI adapters (`claude-code`, `codex`, `cursor`, `opencode`, `codebuddy`, `kimi-code`, `deepseek`, `pi`, `antigravity`, `zcode`) using private `HOME`, `env_clear()`, and `Dockerfile.sandbox` containers.
5. **Workflow-Level Manager Agent & Buffered Node Reports**: Optional embedded supervision declared under `WorkflowIr.manager`. Normal completions (plus skipped nodes and failures already handled by static `OnFailure` edges) only append redacted entries to `node_reports.jsonl` (persisted in `ArtifactBlobStore` with a read-only mirror under `.zhuye_flow_scratch/_manager/`), triggering **zero** extra LLM calls. Only unhandled node failures (after retries and self-loops are exhausted) or workflow completion activate the Manager Agent with cached logs to execute recovery (`retry_node` / `jump_to` / `pass_node` / `ask_human` / `fail_run`) or final review (`complete` / `trigger_workflow` / `ask_human` / optional `jump_to`).
6. **Workspace RPC, MCP Ecosystem & Remote Runners**: `flow-api` coordinates interactive file trees, SHA-256 optimistic editing, Git Diff/Log, and terminal `exec` via PostgreSQL `workspace_ops`, serves Streamable HTTP MCP tools at `/mcp`, pairs with `zhuye-flow mcp` (stdio bridge) and `zhuye-flow runner` (remote executor daemon), and powers the React 19 Studio with AI Workbench, SVG delivery charts, Markets, Runners, RSI Evolution, Governance, `⌘K` Command Palette, and 4-step Onboarding Wizard.
