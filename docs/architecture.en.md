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
3. **Explicit Schema Migrations & Seeding**: Schema changes live in `migrations/001..017_*.sql` (adding sandbox profiles, container events, console session frames, `runs.sandbox_overrides`, node telemetry/phase timings/context receipts, trace event metadata, `node_steers`, and `toolhub_tools` / `toolhub_versions` / `toolhub_policies` / `capability_requests`) and apply only via `zhuye-flow migrate`; generic roles, rules, seed ToolHub tools, and SOP blueprints (including `builtin-tool-forge`) load explicitly via `zhuye-flow seed-blueprints`.
4. **Dual-Mode Sandboxes, Full-Pipeline Container Execution & Egress Proxy**: Workflows support `ephemeral` (with CoW seeding and dry-run GC) and `persistent` sandboxes (`pause`/`unpause`/`restart`/`recreate`/`clone`), three-tier config merge (Workflow → Run → Node), and spec-hash drift detection. `flow-worker` exclusively holds `/var/run/docker.sock`; in-container `flow-sandbox-exec` (zero DB/master key) receives invocation JSON via stdin and streams JSONL events over stdout (external CLIs use `0600` `--env-file`, avoiding `-e K=V` argv secrets). `allowlist` networking provisions an `--internal` Docker network with an HTTP CONNECT allowlist proxy blocking private/metadata IPs (failing closed to `--network none` if unavailable).
5. **Default Macro-Node Progress & Workflow Manager Agent**: Regardless of whether `WorkflowIr.manager` is enabled, the Run Inspector defaults to **Macro Node Progress** (completion bar, elapsed time, per-model usage slices, phase waterfall, clickable sandbox badge) with drill-down into multi-attempt history, structured Agent Trace (`thinking`/`tool`/`command`/`gate` findings/truncation flags), context receipts, and runtime steering (`node_steers`). The optional Manager Agent retains buffered two-state reporting.
6. **Workspace RPC, Container Console Relay & Remote Runners**: `flow-api` coordinates Docker runtime probes, redacted inspect snapshots, historical/live SSE logs, CPU/mem/PIDs/IO stats, `docker top`, bidirectional WebSocket terminals, and SHA-256 optimistic IDE operations via PostgreSQL `workspace_ops` and `sandbox_console_*` + `LISTEN/NOTIFY` without ever mounting `docker.sock`. Web sessions use `HttpOnly; SameSite=Lax` cookies (Bearer/PAT retained for CLI/MCP/Runners), site previews enforce `sandbox` CSP + `nosniff`, and `POST /mcp` is the single canonical MCP gateway route.
7. **Built-in ToolHub & Dynamic Capability Extension (Tool-Forge)**: Supports 5 reusable tool runtime kinds (`script`, `http_template`, `composite`, `mcp_adapter`, and in-process `wasm` via read-only upstream `zhuye-wasm`). When a running workflow hits a capability gap, Agents search ToolHub first via `toolhub_search` or submit `request_capability_extension` to launch the independent `builtin-tool-forge` workflow (requirement review → planning & approval → sandbox build & deterministic `toolhub_verify` → review → publish confirmation & atomic `toolhub_publish`), supporting both `wait_and_resume` (suspending as `waiting_capability`, hot-reloading and auto-resuming on publish, or falling back to human approval on failure) and `async` modes. See [toolhub.en.md](toolhub.en.md).
