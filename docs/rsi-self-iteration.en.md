# Recursive Self-Improvement (RSI) Architecture Blueprint for the ZhuYe-Family

<p align="center">
  <a href="rsi-self-iteration.md">中文</a> · <b>English</b>
</p>

> **Scope & Implementation Boundary**: This document serves as the top-level architectural design blueprint for safe, verifiable, and reversible **Recursive Self-Improvement (RSI)** across `ZhuYe-Flow` and the upstream pure runtime framework `ZhuYe`. It is strictly a **design-first blueprint**: **no RSI self-modification code is implemented in this cycle**. Future engineering phases must unlock progressively against the exit criteria defined in Section 7.

---

## 1. Core Objectives & First Principles

Naive "self-evolving" agent systems repeatedly fail in two predictable ways:
- **Self-Grading Drift (Goodhart's Law)**: Agents propose patches, grade themselves, and auto-promote changes that game internal heuristics while silently degrading real-world task reliability.
- **Unbounded Self-Modification**: Automated mutations touch evaluation suites, authorization logic, sandbox boundaries, or approval gates, causing irreversible security regressions or cascading failures.

To prevent both failure modes, RSI in `ZhuYe-Flow` and `ZhuYe` obeys four **non-negotiable first principles**:
1. **Assertions-First, LLM Judge Second**: Every candidate improvement must first pass deterministic offline tests, regression suites, static architecture guards, and schema contracts. Subjective LLM scoring can never override a deterministic failure.
2. **Immutable Anchored Benchmarks**: Golden regression suites and safety invariants are sealed and read-only. No RSI proposal may modify anchored benchmarks or scoring formulas.
3. **Isolated Shadow & Canary Verification**: Every candidate must be verified in isolated workspaces and snapshot sandboxes via real forked/shadow replay before small-percentage canary rollout; direct unverified mutation of production assets is forbidden.
4. **Reversible & Tiered Autonomy**: Evolution progresses through four bounded tiers — **L0 Observation & Benchmarks → L1 Platform Assets → L2 Workflow Topology & Runtime → L3 Self-Hosting Codebase PRs** — each with explicit approval gates, circuit breakers, and atomic rollback.

---

## 2. Current Codebase Baseline & Honest Gap Audit

### 2.1 Existing `ZhuYe-Flow` Skeleton & Gaps

| Component / Tables | What Exists Today | Honest Gaps (Why It Is Not Yet True RSI) |
|---|---|---|
| `run_evaluations` (`flow-domain/src/run_eval.rs`, `flow-worker/src/post_run.rs`) | Deterministic 6-dimension post-run scoring (control, latency, tools, tokens, recovery, delivery) with grades A–D and recommendations | Single-run heuristic only; lacks cross-run failure clustering, root-cause attribution, and benchmark deltas |
| `evolution_findings` / `evolution_proposals` (`flow-api/src/routes/eval_evolution.rs`) | CRUD tables, Level 0–3 metadata, `anchor-*` freeze guard, and proposal lifecycle statuses | Passive CRUD: `release_proposal` **only materializes `asset_kind == "rule"`** and cannot apply patches to Roles, Prompts, Skills, ToolHub tools, or Workflow topologies |
| `evo_replays` (`flow-api/src/routes/eval_replay.rs`) | Replay table + `compute_beta_binomial_score` (7-day half-life posterior scoring) | **Critical Gap**: `execute_proposal_replay` only re-scores historical `source_run_id` stats (`deterministic_reeval`); it does **not** actually re-execute the patched asset in a sandbox |
| `canary_proposal` & `run_asset_pins` (migrations `009` / `025`) | Stores `canary_percent` on proposals and pins asset versions per run | `run_launch.rs` has no traffic-splitting Canary Router and no automated regression rollback watcher |
| `run_checkpoints` / `fork_replay` (migration `023`) | Persists superstep checkpoints and non-destructive forked replay diffs | Not yet wired into `evolution_proposals` shadow experiments |

### 2.2 Existing Upstream `ZhuYe` Primitives Ready for Future RSI Reuse

| Upstream Crate | Existing Primitives | Future RSI Role |
|---|---|---|
| `zhuye_eval` | `EvalRunner` (assertions-first + `LlmJudge`), 10 deterministic assertion kinds, `pass@k` / `pass^k`, `RegressionGate`, `EarlyStopper` | **L0 Benchmark Evaluation Engine** replacing stub re-scoring |
| `zhuye_skills` | `candidates` quarantine (`.zhuye/skills-candidates/`, SHA-256 tamper check, supply-chain scan), `script_guard` (script-family hallucination & capacity guards), `SkillMetrics` | **L1 Skill Quarantine & Hallucination Gate** |
| `zhuye_memory` | Zero-LLM `Consolidator`, `ErrorSolutionCache` (error fingerprint → verified fix), hybrid BM25 + vector RRF retrieval | **Cross-Run Lesson Memory & Fast Error Recovery** |
| `zhuye_model_routing` | `PositiveRecoveryTracker` (account-wide vs single-agent failure isolation + positive-evidence cooldown release) | **L1 Model Routing Attribution & Adaptive Failover** |
| `zhuye_discussion` | `DiscussionOrchestrator` + `CouncilRunner` (multi-subagent round deliberation + structured Lead synthesis) | **Root-Cause Red/Blue Critique Council** |

---

## 3. Coupling with the Four Infrastructure Pillars

The four foundational capabilities being built ahead of RSI directly serve as its execution substrate:

```mermaid
flowchart TB
    subgraph Foundation["Four Foundational Infrastructure Pillars"]
        F1["Pillar 1: Multi-Subagent Discussion + Tool Creation/Iteration<br/>(CouncilRunner + Tool-Forge + toolhub_invocations)"]
        F2["Pillar 2: Universal Sub-Workflow Suspend & Resume<br/>(subflow_invocations + WaitingSubflow + invoke_subworkflow)"]
        F3["Pillar 3: Per-Node Agent Runtime & Asset Isolation<br/>(AgentRuntimeProfile + RunSandboxPool + NodeContextReceipt)"]
        F4["Pillar 4: Extreme Tiered Sandbox Snapshots<br/>(zhuye_sandbox::tiered + gVisor runsc + Wake-Makes-Room)"]
    end

    subgraph RSI["Full-Stack Tiered RSI Loop (Blueprint Scope)"]
        O["1. Observe & Cluster Failures<br/>(Telemetry / RunEval / ToolMetrics / CI)"]
        D["2. Multi-Subagent Root-Cause Debate<br/>(Proposer / Red-Teamer / Guardian -> Verdict)"]
        E["3. Real Sandboxed Fork Replay & Anchored Eval<br/>(Checkpoint Fork + zhuye_eval pass^k + Zero Regression)"]
        C["4. Controlled Canary Routing & Posterior Gate<br/>(Canary Router + Beta-Binomial + Auto Rollback)"]
        P["5. Atomic Promotion or Self-Hosted PR<br/>(L1/L2 Asset Release | L3 Cross-Repo PR + Human Merge)"]
        O --> D --> E --> C --> P --> O
    end

    F1 -->|"Deliberation council & tool iteration pipeline"| D
    F2 -->|"Suspend parent runs for diagnostic/verification subflows"| E
    F3 -->|"Strict isolation between baseline and candidate runtimes"| E
    F4 -->|"Sub-second snapshot density for parallel shadow replay"| E
```

---

## 4. Four-Tier Progressive RSI Architecture (L0 → L3)

### 4.1 L0: Immutable Anchors & Real Evaluation Substrate

1. **Two-Tier Benchmark Suites**:
   - **Anchored Golden Suite**: Sealed per project/platform with SHA-256 digests and `immutable = true`. Must pass with **zero regressions** on every candidate.
   - **Blind Holdout Suite**: Mounted read-only only during final promotion scoring and never exposed to proposal-authoring agents, preventing prompt/tool overfitting.
2. **Real Sandboxed Shadow Replay**:
   - Clones baseline and candidate environments from fast gVisor `Snapshot` warm templates at historical `run_checkpoints` plus anchored benchmark tasks.
   - Executes `zhuye_eval::EvalRunner` (assertions-first, then blind `LlmJudge` on soft dimensions) with multi-trial `pass^k` stability checks ($k = 3$).
3. **Pareto Multi-Objective Utility**:
   - **Hard Veto Constraints**: 0 safety violations, 0 anchored regressions, 0 schema/contract breaks.
   - **Objective Score**: $$\Delta U = w_q \cdot \Delta \text{PassRate} + w_r \cdot \Delta \text{Stability}(pass^k) - w_c \cdot \Delta \text{Cost} - w_t \cdot \Delta \text{Latency}$$
   - Promotion requires all hard constraints passing, $\Delta U > \epsilon$, and Beta-Binomial posterior lower bound strictly improving over baseline.

### 4.2 L1: Platform Runtime Asset RSI (Low Risk, High Cadence)

Targets versioned declarative assets inside `ZhuYe-Flow`: **Rules, Prompts, Agent Roles, Skills, ToolHub Tools, and Model Routing Policies**.
1. **Observe**: Failure clustering from `run_evaluations`, elevated error rates in `toolhub_invocations`, and human rejection feedback.
2. **Debate & Hypothesize**: Independent diagnostic sub-workflow runs `CouncilRunner` with three roles — **Proposer** (minimal diff patch), **Red-Teamer** (edge cases & side effects), and **Guardian** (safety boundaries & `script_guard` check) — synthesized by the Lead agent.
3. **Quarantine & Verify**: Skills stage in `zhuye_skills::candidates`, ToolHub upgrades execute via `builtin-tool-forge` `iterate_existing` regression testing, and Rule/Role/Prompt patches undergo L0 real shadow replay.
4. **Canary & Circuit Breaker**: `flow-storage::run_launch::freeze_snapshot` routes `canary_percent` (`10% → 30% → 100%`) of eligible runs to the candidate asset, pinned in `run_asset_pins`. Online regression triggers automatic rollback to `0%` and records failure lessons in `zhuye_memory`.

### 4.3 L2: Workflow Topology & Runtime RSI (Medium Risk, Human-Gated)

Uses `node_runs.phase_timings`, rework heatmaps, and `NodeContextReceipt` telemetry to emit `WorkflowDeltaSpec` (`extends`) proposals:
- Parallelizing independent sequential chains + inserting `Join` nodes;
- Adding deterministic `VerificationGate` commands or dedicated ToolHub validators ahead of high-rework nodes;
- Splitting bloated nodes into isolated `AgentRuntimeProfile`s or reusable `SubFlow`s.
Every L2 proposal requires passing topology validation, preflight, L0 shadow replay, and **mandatory human maintainer approval**.

### 4.4 L3: Self-Hosting Codebase RSI (`ZhuYe` & `ZhuYe-Flow` Repositories)

Enables `ZhuYe-Flow` to run governed engineering workflows on its own repository (and upstream `ZhuYe`):

```mermaid
flowchart LR
    T["1. Signal Intake<br/>CI Failures / Prod Traces /<br/>Issues / Perf Regressions"]
    C["2. Multi-Subagent Arch Review<br/>Verify AGENTS.md & LESSONS.md<br/>Produce Minimal Plan"]
    W["3. Isolated Sandbox Coding<br/>Dedicated Git Worktree +<br/>gVisor Snapshot Container"]
    R["4. Anti-Fake-Green Check<br/>Prove Old Code FAILs New Test<br/>Then New Code PASSes"]
    G["5. Deterministic Gates<br/>make pr / make main / make e2e<br/>+ Zero Anchored Regression"]
    S["6. Readonly Security Review<br/>Check Safety Constitution &<br/>Boundary Invariants"]
    H["7. Open PR + Evidence Pack<br/>(Diff + Logs + Bench Deltas)<br/>Mandatory Human Merge"]

    T --> C --> W --> R --> G --> S --> H
```

#### Cross-Repository Self-Hosting Protocol (`ZhuYe` ↔ `ZhuYe-Flow`)

Respecting the read-only `zhuye-agent/` submodule invariant:
1. Changes belonging to core agent execution, orchestration, eval, or sandbox primitives run exclusively in an upstream **`ZhuYe` self-hosting workflow** and must be reviewed and merged into `ZhuYe` `main` first.
2. Merging upstream triggers a downstream **`ZhuYe-Flow` Submodule Sync Workflow** that updates `zhuye-agent`, verifies root `Cargo.toml` mirrors, runs `make pr && make main`, and opens a sync PR for human approval.
3. Rejected or reverted L3 proposals distill candidate lessons for `docs/LESSONS.md` so repeated failure patterns are prevented structurally.

---

## 5. Safety Constitution & Anti-Gaming Boundaries

### 5.1 Immutable Core (Machine-Enforced Path & Asset Lock)

No automated RSI proposal may modify:
1. **Benchmarks & Scoring Truth**: Sealed `anchored` / `holdout` suites, `flow-domain/src/run_eval.rs` scoring weights, and `zhuye_eval` assertion engines.
2. **Authentication, RBAC & Secret Vaults**: `flow-api/src/auth*.rs`, `flow-domain/src/rbac.rs`, `flow-domain/src/vault.rs`, `crates/resources/permissions/`, and `crates/resources/secrets/`.
3. **Sandbox & Isolation Boundaries**: `zhuye_sandbox` fail-closed enforcement, `UntrustedGate`, `ip_safety` SSRF filters, `sandbox_egress` allowlist proxies, and `flow-sandbox-exec` secret stripping.
4. **RSI Governance Itself**: Constitution path guards, mandatory L2/L3 human approval gates, statistical significance thresholds, and circuit-breaker parameters.

### 5.2 Runtime Safeguards

| Safeguard | Mechanism |
|---|---|
| **Budget Caps** | Daily per-project/platform limits on proposal count, parallel replay sandboxes, and USD/token spend |
| **Rollback Circuit Breaker** | Two consecutive canary rollbacks on the same asset/project automatically pause evolution until human review |
| **Anti-Gaming & Diversity** | Forbids passing by deleting tests or weakening gates; maintains a Pareto archive across cost/quality/latency to prevent mode collapse |
| **Hallucination & Capacity Guards** | Enforces `zhuye_skills::script_guard::detect_unexpected_script_drift` and active capacity caps on all generated assets |

---

## 6. Future Conceptual Schema & Proposal State Machine

> Reference design only — **no SQL migrations are created in this cycle**.

| Conceptual Table | Responsibility | Key Fields |
|---|---|---|
| `rsi_benchmarks` | Sealed anchored & blind holdout benchmark suites | `id`, `project_id`, `key`, `suite_kind` (`anchored`\|`holdout`), `cases_json`, `sha256_seal`, `immutable`, `created_by` |
| `rsi_experiments` | Real paired sandbox shadow-replay experiments | `id`, `proposal_id`, `benchmark_id`, `baseline_run_ids`, `candidate_run_ids`, `pass_at_k`, `pass_power_k`, `pareto_delta_json`, `zero_regression_ok`, `verdict` |
| `rsi_canary_routes` | Active traffic-splitting rules consumed by `run_launch` | `id`, `project_id`, `asset_kind`, `asset_key`, `baseline_ref`, `candidate_ref`, `canary_percent`, `min_samples`, `status`, `circuit_breaker_tripped` |
| `rsi_constitution_audit` | Audit trail of immutable-core blocks & reviews | `id`, `proposal_id`, `target_paths`, `decision`, `rule_violated`, `created_at` |

```mermaid
stateDiagram-v2
    [*] --> Observed: Failure Cluster / Eval Drop / Tool Errors
    Observed --> Debating: Multi-Subagent Root-Cause Council
    Debating --> Rejected: Non-Issue / Constitution Violation
    Debating --> Drafting: Structured Candidate Patch
    Drafting --> ShadowReplay: Real Fork Replay + Anchored Eval
    ShadowReplay --> Rejected: Assertion Fail / Anchor Regression / No Gain
    ShadowReplay --> PendingReview: Hard Gates Green + Posterior Gain
    PendingReview --> Rejected: Human Reject (Record Lesson)
    PendingReview --> Canary: Approve Canary (L1) / Open PR (L3)
    Canary --> RolledBack: Online Regression -> Auto 0% Rollback
    Canary --> Promoted: Min Samples + Significant Posterior Win
    RolledBack --> [*]
    Promoted --> [*]
    Rejected --> [*]
```

---

## 7. Phased Roadmap & Quantitative Exit Gates

| Phase | Scope | Autonomy Level | Quantitative Exit Criteria |
|---|---|---|---|
| **Phase 0: Infrastructure (Active Now)** | Sub-workflows, per-node runtime isolation, multi-subagent council & tool iteration, gVisor tiered snapshots | Infrastructure | All 4 pillars pass `make pr` / `make main` / `make e2e` |
| **Phase 1: L0 Real Replay & Anchors** | Implement `rsi_benchmarks`, replace stub `eval_replay.rs` with real sandbox fork replay + `zhuye_eval`, enforce constitution path guard | Read-only eval & offline experiments | Offline-to-online correlation ≥ 0.85; 100% constitution guard test pass |
| **Phase 2: L1 Human-Gated Loop** | End-to-end Rule/Prompt/Role/Skill/ToolHub diagnosis → real replay → Canary Router → auto rollback with human approval | Semi-automated (human approves canary & release) | 20 consecutive L1 proposals with 0 safety incidents, 0 anchor regressions, rollback MTTR < 30s |
| **Phase 3: L1 Low-Risk Auto-Canary & L2 Topology** | Auto-10% canary for low-risk read-only tweaks; L2 workflow Delta suggestions (human-gated) | L1 low-risk semi-autonomous / L2 human-gated | L1 false-promotion rate < 5%; adopted L2 deltas cut latency or rework ≥ 15% |
| **Phase 4: L3 Self-Hosting Codebase PRs** | Controlled RSI engineering workflows on `ZhuYe` & `ZhuYe-Flow` repos submitting evidence-backed PRs (**human merge permanently mandatory**) | Automated PRs / Human merge authority | 100% anti-fake-green proof; ≥ 80% first-run CI green; rising first-review PR acceptance |

---

## 8. Key Risks & Mitigations

| Risk | Failure Mode | Mitigation |
|---|---|---|
| **Goodhart Gaming** | Patches optimize judge wording or drop strict checks | Assertions-first deterministic gates + sealed anchored & holdout suites |
| **Cascading Regressions** | Overlapping concurrent canaries obscure causality | Single active canary per asset dimension + `run_asset_pins` attribution + rollback circuit breaker |
| **Sandbox / Token Cost Explosion** | High-frequency replays exhaust RAM or LLM budget | gVisor tiered snapshot warm pool (`zhuye_sandbox::tiered`) + strict daily cost/run budgets |
| **Small-Model Hallucination** | Background distillation injects corrupted scripts or bloated skills | Upstream `zhuye_skills::script_guard` + capacity caps + `candidates` quarantine |
| **Upstream Model Drift** | Provider model updates skew before/after scores | Paired concurrent A/B execution of baseline and candidate on identical model versions |
