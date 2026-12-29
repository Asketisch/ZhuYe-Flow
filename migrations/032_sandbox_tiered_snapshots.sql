-- 032: 四级沙箱极限快照状态字段与层级流转审计表

ALTER TABLE sandboxes
    ADD COLUMN IF NOT EXISTS tier TEXT NOT NULL DEFAULT 'hot',
    ADD COLUMN IF NOT EXISTS snapshot_uri TEXT,
    ADD COLUMN IF NOT EXISTS snapshot_kind TEXT,
    ADD COLUMN IF NOT EXISTS snapshot_size_bytes BIGINT,
    ADD COLUMN IF NOT EXISTS snapshot_created_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS snapshot_meta JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS last_wake_latency_ms INTEGER,
    ADD COLUMN IF NOT EXISTS tier_changed_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_sandboxes_tier_last_used
    ON sandboxes (tier, last_used_at ASC NULLS FIRST)
    WHERE destroyed_at IS NULL;

CREATE TABLE IF NOT EXISTS sandbox_tier_events (
    id            UUID PRIMARY KEY,
    sandbox_id    UUID NOT NULL REFERENCES sandboxes(id) ON DELETE CASCADE,
    from_tier     TEXT,
    to_tier       TEXT NOT NULL,
    snapshot_kind TEXT,
    latency_ms    INTEGER,
    size_bytes    BIGINT,
    reason        TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_sandbox_tier_events_sbx_time
    ON sandbox_tier_events (sandbox_id, created_at DESC);
