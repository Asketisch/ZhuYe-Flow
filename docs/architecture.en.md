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
3. **Explicit Schema Migrations & Seeding**: Schema changes live in `migrations/001..005_*.sql` and apply only via `zhuye-flow migrate`; generic roles and SOP blueprints load explicitly via `zhuye-flow seed-blueprints`.
4. **External CLI Sandbox Isolation**: `claude-code`, `codex`, `cursor`, and `opencode` execute inside per-node isolated `HOME` directories with scrubbed host environments and communicate gate verdicts via stdio `flow-gate-mcp`.
5. **Web Studio**: `web/` uses React 19 + Vite 6 + TypeScript + `@xyflow/react` for dual-theme Warm Graphite UX, zh/en i18n, bidirectional Canvas ↔ TOML authoring, live SSE inspection, and approval inbox workflows.
