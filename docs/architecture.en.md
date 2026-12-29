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
2. **Read-Only `zhuye-agent/` Submodule**: The core `ZhuYe` runtime and `zhuye-sandbox` execute in-process via `zhuye-agent/` (synced to upstream `v0.1.33+` / `cf32c7a05cd5c02c6dab9880339392fa83f6d35e`) with de-prefixed crate paths, `[workspace.dependencies]`, and `[workspace.lints]` mirrored in the root `Cargo.toml`. Future submodule bumps must keep root `Cargo.toml` mirrors aligned.
3. **Explicit Schema Migrations & Seeding**: Schema changes live in `migrations/001..026_*.sql` (adding sandbox profiles, container events, console session frames, `runs.sandbox_overrides`, node telemetry/phase timings/context receipts, trace event metadata, `node_steers`, `toolhub_*` / `capability_requests`, triage queues & structured question cards, Cycles/Modules/Relations/Views, backlinks & activity timelines, Pin Data & Checkpoint/Fork lineage, claim funnels, and `026_security_constraints_and_indexes.sql` security constraints/indexes) and apply only via `zhuye-flow migrate`; generic roles, rules, seed ToolHub tools, and SOP blueprints (including `builtin-tool-forge`) load explicitly via `zhuye-flow seed-blueprints`.
4. **Dual-Mode Sandboxes, Container Execution & Fail-Closed Host Isolation**: Workflows support `ephemeral` and `persistent` sandboxes with three-tier config merge and spec-hash drift detection. `flow-worker` exclusively holds `/var/run/docker.sock` (the `runtime-api` image runs non-root without Docker CLI); in-container `flow-sandbox-exec` (zero DB/master key) receives JSON via stdin and streams JSONL over stdout (external CLIs use `0600` `--env-file`). Script, Hook, and stdio MCP executions fail closed on unsandboxed hosts by default unless `ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1` is explicitly enabled for offline dev/tests.
5. **Macro-Node Progress & Observability**: Regardless of whether `WorkflowIr.manager` is enabled, the Run Inspector defaults to **Macro Node Progress**; the control plane exposes `/livez`, DB-backed `/readyz`, Prometheus `/metrics`, and project-level live events `GET /api/v1/projects/{id}/events` (over the multiplexed `PgListenerHub` `LISTEN/NOTIFY` hub).
6. **Workspace RPC, Container Console Relay & Remote Runners**: `flow-api` coordinates Docker runtime probes, redacted inspect snapshots, historical/live SSE logs, resource stats, interactive WebSocket terminals, and SHA-256 optimistic IDE operations via PostgreSQL `workspace_ops` and `sandbox_console_*` + `LISTEN/NOTIFY`. Web sessions use `HttpOnly; SameSite=Lax` cookies (Bearer/PAT retained for CLI/MCP/Runners), site previews enforce `sandbox` CSP + `nosniff`, and `POST /mcp` is the single canonical MCP gateway route.
7. **Built-in ToolHub & Dynamic Capability Extension (Tool-Forge)**: Supports 5 reusable tool runtime kinds (`script`, `http_template`, `composite`, `mcp_adapter`, and in-process `wasm` via read-only upstream `zhuye-wasm`), `toolhub_search`, and `request_capability_extension` launching `builtin-tool-forge` in `wait_and_resume` or `async` mode. See [toolhub.en.md](toolhub.en.md).
8. **Full-Stack RSI Self-Iteration Blueprint (Planned)**: Defines the L0 immutable anchored benchmark substrate, L1 asset canary self-iteration, L2 workflow topology tuning, L3 cross-repo self-hosting PR pipeline, and immutable safety constitution boundaries. See [rsi-self-iteration.en.md](rsi-self-iteration.en.md).
