# Built-in ToolHub & Dynamic Capability Extension (Tool-Forge)

<p align="center">
  <a href="toolhub.md">中文</a> · <b>English</b>
</p>

## 1. Overview

During real-world workflow execution, Agents frequently hit capability gaps where static presets are insufficient — such as deterministic structured validation, dynamic multi-step content assembly, or reusable API wrappers.

`ZhuYe-Flow` closes this loop via an **independent Tool-Forge workflow (`builtin-tool-forge`) + built-in ToolHub registry**:

1. **Reuse First**: Agents query published stable tools via the built-in `toolhub_search` tool before proposing new ones.
2. **Structured Capability Request**: When no existing tool fits, an Agent (or the Workflow Manager Agent) calls `request_capability_extension` — or users submit a request via Web UI / MCP.
3. **Governed Tool-Forge Pipeline**: The platform triggers an independent `builtin-tool-forge` Run covering: requirement review & deduplication → architecture planning → human plan approval → sandbox implementation → deterministic test verification (`toolhub_verify`) → independent code review → human publish confirmation → atomic publication (`toolhub_publish`).
4. **Dual Continuation Modes & Hot-Reload Resume**:
   - **`wait_and_resume`**: Suspends the origin Run as `waiting_capability`. Once the tool is published, the Worker atomically hot-reloads the new `ToolHubSpec` into the origin Run's snapshot and re-queues it. If the forge Run fails or is rejected, the origin Run gracefully falls back to `waiting_approval` so it never hangs indefinitely.
   - **`async`**: Leaves the origin Run unblocked while building and publishing the tool asynchronously in the background for future Runs to reuse.

## 2. Five Supported Runtime Kinds

| Runtime (`runtime.kind`) | Primary Use Case | Security Boundary |
|---|---|---|
| `script` | Sandboxed Python / Shell / Node scripts (JSON stdin → stdout) | Runs inside workflow sandbox with strict timeout and scoped env |
| `http_template` | Declarative HTTP request templates + Vault secrets | Strict `minijinja` rendering + `allowed_domains` allowlist + SSRF/DNS pinning + no redirects |
| `composite` | Multi-step ToolHub pipelines + Jinja2 dynamic content assemblers | Deterministic step execution with strict undefined template checks |
| `wasm` | In-process WASI components via read-only upstream `zhuye-wasm` | Stored in `LocalFsBlobStore` + mandatory SHA-256 verification + HTTP allowlist |
| `mcp_adapter` | Wraps and reuses existing `McpServerSpec` capabilities | Inherits MCP server scope and credential boundaries |

## 3. Enabling Capability Extension in a Workflow

Configure `[capability_policy]` in workflow TOML and bind existing ToolHub tools on roles or nodes:

```toml
[capability_policy]
enabled = true
default_mode = "wait_and_resume"
allow_auto_trigger = true
max_requests_per_run = 2
forge_workflow_key = "builtin-tool-forge"

[[nodes]]
id = "analyze"
title = "Data Analysis & Brief Assembly"
kind = "agent"
toolhub_tools = ["json-schema-validator", "markdown-brief-assembler"]
```

## 4. Project Governance & Approval Policies

Dual human approval gates (**plan review** + **publish confirmation**) are enabled by default. Project administrators can customize them in the Web UI (`Knowledge & Market → ToolHub → Project ToolHub Governance Policy`) or via `PUT /api/v1/projects/{id}/toolhub-policy`:

- `require_plan_approval`: Require human sign-off on the tool design plan (default `true`).
- `auto_publish_on_green`: Skip the final publish approval gate when sandbox verification and review are green (default `false`).
- `allow_wasm` / `allow_network_tools`: Toggle WASM and outbound HTTP template tools per project.
- `default_forge_workflow_key`: Point to a project-customized forge workflow derived via `extends = "builtin-tool-forge"`.

## 5. CLI & API Entrypoints

- Migrate schema and seed built-in blueprints + ToolHub seed tools:
  ```bash
  zhuye-flow migrate
  zhuye-flow seed-blueprints
  ```
- Control-plane REST: `/api/v1/toolhub/tools`, `/api/v1/toolhub/validate`, `/api/v1/projects/{id}/toolhub-policy`, `/api/v1/capability-requests`
- MCP Gateway tools: `list_toolhub`, `get_toolhub_tool`, `request_tool_forge`, `list_capability_requests`
