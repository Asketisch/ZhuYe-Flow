-- 015: 节点细粒度观测字段、事件追踪索引与运行中引导队列

ALTER TABLE node_runs
    ADD COLUMN IF NOT EXISTS sandbox_id UUID REFERENCES sandboxes(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS container_name TEXT,
    ADD COLUMN IF NOT EXISTS duration_ms BIGINT,
    ADD COLUMN IF NOT EXISTS failure_reason TEXT,
    ADD COLUMN IF NOT EXISTS current_activity TEXT,
    ADD COLUMN IF NOT EXISTS session_id TEXT,
    ADD COLUMN IF NOT EXISTS phase_timings JSONB NOT NULL DEFAULT '[]'::jsonb,
    ADD COLUMN IF NOT EXISTS context_receipt JSONB,
    ADD COLUMN IF NOT EXISTS rollout_uri TEXT;

ALTER TABLE run_events
    ADD COLUMN IF NOT EXISTS attempt INT,
    ADD COLUMN IF NOT EXISTS span_id TEXT,
    ADD COLUMN IF NOT EXISTS parent_span_id TEXT,
    ADD COLUMN IF NOT EXISTS stream TEXT,
    ADD COLUMN IF NOT EXISTS truncated BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS full_output_uri TEXT;

CREATE INDEX IF NOT EXISTS idx_run_events_run_node_seq
    ON run_events(run_id, node_id, seq ASC);

CREATE INDEX IF NOT EXISTS idx_run_events_run_cat_seq
    ON run_events(run_id, category, seq ASC);

CREATE TABLE IF NOT EXISTS node_steers (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL,
    node_attempt INT,
    content TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'delivered', 'expired', 'cancelled')),
    created_by UUID REFERENCES users(id),
    delivered_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_node_steers_pending
    ON node_steers(run_id, node_id, created_at ASC)
    WHERE status = 'queued';
