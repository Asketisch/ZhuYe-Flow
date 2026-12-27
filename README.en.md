# ZhuYe-Flow

<p align="center">
  <a href="README.md">中文</a> · <b>English</b>
</p>

**ZhuYe-Flow** is the team-oriented workflow orchestration platform in the `ZhuYe-Family` ecosystem, designed for freely combining **deterministic Tasks** and **AI Agents** across software delivery and general automation workflows.

## Core Capabilities

- **Composable Task + Agent Workflows**: Unified `WorkflowIr` combining deterministic tasks (Shell / HTTP / Git / Artifact / Transform), AI Agents (in-process `ZhuYe`, offline `Mock`, and 10 external CLIs: `claude-code` / `codex` / `cursor` / `opencode` / `codebuddy` / `kimi-code` / `deepseek` / `pi` / `antigravity` / `zcode`), and control nodes (Human Approval gates / `SubFlow` / `Join` / `finally_nodes`).
- **Workflow-Level Manager Agent & Buffered Node Reports**: Optional embedded supervisor configured via `WorkflowIr.manager` (Studio workflow settings, read-only by default). Normal completions, skipped nodes, and failures already handled by static `OnFailure` edges only append redacted entries to `node_reports.jsonl` (persisted in `ArtifactBlobStore` with a read-only mirror under `.zhuye_flow_scratch/_manager/`), triggering **zero** extra LLM calls. Only unhandled node failures (after retries and self-loops are exhausted) or workflow completion wake the Manager Agent with cached logs to perform failure recovery (`retry_node` / `jump_to` / `pass_node` / `ask_human` / `fail_run`) or final review and downstream chaining (`complete` / `trigger_workflow` / `ask_human` / optional `jump_to`), guarded by `max_interventions`, `on_exhausted`, and `on_manager_error`. Run Inspector provides a dedicated Manager Agent tab with the intervention timeline and `node_reports.jsonl` download.
- **AI Chat Workbench & Team Rooms**: Conversational assistant supporting `@role` / `@workflow` / `@repository` references, executor/model/reasoning-effort switching, `Auto / Confirm / Plan` permission proposals, instant workflow dispatch into linked workspace Run IDEs, and persistent multi-user collaboration rooms.
- **Knowledge Connectors, MCP Market & SkillHub Store**: Read-only connectors for WeKnora / Obsidian / Notion / SiYuan / Feishu / local docs with health probes & search injection, plus curated MCP Marketplace & SkillHub skill browser with one-click project installation.
- **Remote Runners, Notification Bots & AI Schedules**: One-time bind codes and `zhuye-flow runner` remote agent daemon (runtime probing + heartbeats), WeCom / Feishu / DingTalk / Webhook bots (with HMAC signing & delivery logs), prompt-direct AI scheduled tasks (`ai_prompt`) + Cron 5x preview, and a Shared Schedule template catalog.
- **Static Site Previews, Run Quality Evaluation & RSI Evolution**: `[metadata.preview]` archives static build artifacts cleanly for inline SPA serving; 6-dimension Run quality evaluator generates actionable findings with one-click rule adoption; RSI workbench manages Findings & Proposals through `Replay → Canary → Release / Rollback`.
- **Personal API Tokens (`zf_pat_`), Governance & CLI Tools**: PAT creation/reveal/revocation, personal Git SSH/HTTP & GitHub tokens, Business Domain delivery P50/P95 & MR reports, project archive/restore & join request workflows, plus `zhuye-flow mcp` stdio proxy, `⌘K` Command Palette, and 4-step Quick Access Onboarding Wizard.
- **Bidirectional Canvas & TOML Studio**: React 19 + `@xyflow/react` visual designer synced losslessly with TOML definitions (including multi-level `extends` inheritance), featuring topological auto-layout, node/edge deletion & condition editing, revision rollback/publish, and extended preflight checks.
- **Native `ZhuYe` Embedding & Asset Injection**: Zero-subprocess in-process execution via `zhuye-agent/` with priority-ordered `Rules`, multi-file `Skills`, and bridged stdio/Streamable HTTP `MCP Servers` (supporting JSON bulk import & live `Probe`), reusing `zhuye-sandbox` & `zhuye-sanitize`.
- **Isolated External CLI Adapters**: Drives external Agent CLIs inside isolated per-node `HOME` directories with materialized MCP/Rules/Skills, scrubbed host environments, optional `docker exec` sandbox execution, and stdio `flow-gate-mcp` (zero reverse HTTP calls).
- **Git Repository Registry & Automated Work Branches**: Project Git repo binding & connectivity verification, pre-run repository clone/fetch into isolated `work_branch` via ephemeral non-interactive auth (`GIT_ASKPASS` / `GIT_SSH_COMMAND`), and extended `GitExecutor` (`clone/fetch/pull/push/merge/log/worktree_*`).
- **Dual-Mode Sandboxes (Persistent & Ephemeral)**: Supports **Persistent Sandboxes** (`persistent`, long-lived workspaces/caches/containers across runs) and **Ephemeral Sandboxes** (`ephemeral`, per-run isolated environments with optional CoW seeding from a persistent sandbox, automatically destroyed on success/cancellation while retaining failed workspaces for inspection/retry).
- **Workspace Remote IDE & Granular Run Control**: Control-plane <-> Worker `workspace_ops` RPC over PostgreSQL enables live file trees, SHA-256 optimistic-lock editing, text search, Git Diff/Log inspection, and sandbox terminal execution (`exec`), alongside `wait` long-polling, failed-node `pass`, `retry` / `rerun-from`, pre-escalation artifact capture, `logs.txt` export, and inline artifact preview.
- **Team Collaboration, Issues, Analytics & MCP Gateway**: Dual-layer RBAC, Issue/Requirement tracking & dispatch, AES-256-GCM 3-tier encrypted credential vault, PostgreSQL 17 lease scheduling, Cron toggle/run-now, `POST /mcp` Streamable HTTP MCP gateway, analytics metrics, and optimistic-locking approval inbox.

## Quick Start

```bash
git clone --recursive <repo-url>
cd ZhuYe-Flow

make dev-db
cargo run -p zhuye-flow -- migrate
cargo run -p zhuye-flow -- seed-blueprints
pnpm --dir web install && pnpm --dir web build

cargo run -p zhuye-flow -- all --static-dir web/dist
```

Open `http://localhost:8090` in your browser. By default `ZHUYE_FLOW_ALLOW_SIGNUP` is `false` (fail-closed); run `zhuye-flow bootstrap-admin` to create the initial `platform_admin` account.

### Docker Compose Deployment

Use the one-click deployment script (creates `0600` `.env`, builds split non-root API and Worker images, runs explicit migrations & seeds blueprints):

```bash
./deploy.sh build        # Build Docker images (api / worker / sandbox)
./deploy.sh start        # Build if missing, migrate, seed blueprints, and start all services
./deploy.sh status       # Show service status and probe /readyz
./deploy.sh stop         # Stop service containers (add --clean to remove volumes & local images)
```

Or run manually step by step:

```bash
cp .env.example .env
# Edit .env and set strong random POSTGRES_PASSWORD / ZHUYE_FLOW_MASTER_KEY / ZHUYE_FLOW_JWT_SECRET
docker compose build api worker
docker compose up -d postgres
docker compose run --rm migrate
docker compose run --rm api zhuye-flow seed-blueprints --templates-dir /app/templates
docker compose up -d api worker
```

## Verification Suites

```bash
make check
make clippy
make test
python3 tests/runner.py run --suite pr
python3 tests/runner.py run --suite main
python3 tests/runner.py run --suite release
```

## Documentation

- [Architecture Overview](docs/architecture.en.md) · [系统架构详解](docs/architecture.md)
- [ToolHub & Tool-Forge](docs/toolhub.en.md) · [ToolHub 与动态能力扩展](docs/toolhub.md)
- [Contributor & Agent Guide](AGENTS.md)

## License

Licensed under the [Apache-2.0](LICENSE) License.
