-- 025: 反饥饿 Lease 认领漏斗、执行机能力位协商与 RSI 版本钉住/回放表

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS prepare_lease_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS claim_priority INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_runs_claim_aging
    ON runs(status, claim_priority DESC, created_at ASC)
    WHERE status = 'queued';

ALTER TABLE runner_tasks
    ADD COLUMN IF NOT EXISTS prepare_lease_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS claim_attempt INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS last_error_class TEXT,
    ADD COLUMN IF NOT EXISTS quarantined_at TIMESTAMPTZ;

ALTER TABLE runners
    ADD COLUMN IF NOT EXISTS capability_flags_json JSONB NOT NULL DEFAULT '[]'::jsonb;

CREATE TABLE IF NOT EXISTS run_claim_decisions (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    run_id UUID REFERENCES runs(id) ON DELETE CASCADE,
    worker_id TEXT NOT NULL,
    claim_outcome TEXT NOT NULL CHECK (claim_outcome IN ('claimed', 'skipped', 'empty', 'deferred')),
    reason TEXT NOT NULL CHECK (
        reason IN (
            'ok',
            'no_queued_runs',
            'concurrency_fence',
            'capability_mismatch',
            'lease_contention',
            'prepare_pending'
        )
    ),
    detail_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_run_claim_decisions_recent
    ON run_claim_decisions(created_at DESC, claim_outcome, reason);

CREATE TABLE IF NOT EXISTS run_asset_pins (
    run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    asset_kind TEXT NOT NULL CHECK (asset_kind IN ('agent_role', 'rule', 'workflow')),
    asset_key TEXT NOT NULL,
    pinned_revision INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (run_id, asset_kind, asset_key)
);

CREATE TABLE IF NOT EXISTS evo_replays (
    id UUID PRIMARY KEY,
    proposal_id UUID NOT NULL REFERENCES evolution_proposals(id) ON DELETE CASCADE,
    source_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    replay_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('improved', 'neutral', 'regressed', 'failed')),
    baseline_score DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    replay_score DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    metrics_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_evo_replays_proposal
    ON evo_replays(proposal_id, created_at DESC);
