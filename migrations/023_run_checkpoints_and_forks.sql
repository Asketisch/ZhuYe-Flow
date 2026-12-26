-- 023: 非破坏式 Run Checkpoint 状态去重与 Fork 分支谱系

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS fork_from_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS fork_from_node_id TEXT,
    ADD COLUMN IF NOT EXISTS fork_from_attempt INTEGER,
    ADD COLUMN IF NOT EXISTS checkpoint_seq INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_runs_fork_parent
    ON runs(fork_from_run_id)
    WHERE fork_from_run_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS run_state_blobs (
    blob_hash TEXT PRIMARY KEY,
    storage_uri TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS run_checkpoints (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    parent_checkpoint_id UUID REFERENCES run_checkpoints(id) ON DELETE SET NULL,
    step INTEGER NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('step', 'interrupt', 'fork', 'manual')),
    node_id TEXT,
    variables_hash TEXT NOT NULL,
    completed_node_hashes_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    metadata_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_run_checkpoints_run_step
    ON run_checkpoints(run_id, step ASC, created_at ASC);
