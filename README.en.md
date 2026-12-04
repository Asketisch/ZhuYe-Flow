# ZhuYe-Flow

<p align="center">
  <a href="README.md">中文</a> · <b>English</b>
</p>

**ZhuYe-Flow** is the team-oriented workflow orchestration platform in the `ZhuYe-Family` ecosystem, designed for freely combining **deterministic Tasks** and **AI Agents** across software delivery and general automation workflows.

## Core Capabilities

- **Composable Task + Agent Workflows**: Unified `WorkflowIr` combining deterministic tasks (Shell / HTTP / Git / Artifact / Transform), AI Agents (in-process `ZhuYe`, offline `Mock`, and external CLIs: `claude-code` / `codex` / `cursor` / `opencode`), and control nodes (Human Approval gates / `SubFlow` / `Join` / `finally_nodes`).
- **Bidirectional Canvas & TOML Studio**: React 19 + `@xyflow/react` visual designer synced losslessly with TOML definitions (including multi-level `extends` inheritance) and pre-launch Preflight checks.
- **Native `ZhuYe` Embedding**: Zero-subprocess in-process execution via `zhuye-agent/`, registering `submit_gate_result` and `workflow_get_var` host tools and reusing `zhuye-sandbox` & `zhuye-sanitize`.
- **Isolated External CLI Adapters**: Drives external Agent CLIs inside isolated per-node `HOME` directories with scrubbed host environments and stdio `flow-gate-mcp` (zero reverse HTTP calls).
- **Team Collaboration & Governance**: Dual-layer RBAC, AES-256-GCM 3-tier encrypted credential vault, PostgreSQL 17 lease-based scheduling, `LISTEN/NOTIFY` SSE streaming, and optimistic-locking approval inbox.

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

Open `http://localhost:8090` in your browser; the first registered user automatically becomes `platform_admin`.

### Docker Compose Deployment

```bash
cp .env.example .env
docker compose build
docker compose up -d postgres
docker compose run --rm api zhuye-flow migrate
docker compose run --rm api zhuye-flow seed-blueprints
docker compose up -d api worker
```

## Verification Suites

```bash
make check
make test
python3 tests/runner.py run --suite pr
python3 tests/runner.py run --suite main
python3 tests/runner.py run --suite release
```

## Documentation

- [Architecture Overview](docs/architecture.en.md) · [系统架构详解](docs/architecture.md)
- [Contributor & Agent Guide](AGENTS.md)

## License

Licensed under the [Apache-2.0](LICENSE) License.
