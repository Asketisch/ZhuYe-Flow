-- 014: Docker 沙箱环境模板、运行时快照、审计事件、控制台会话与 Run 级沙箱覆写

CREATE TABLE IF NOT EXISTS sandbox_profiles (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    spec_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    is_default BOOLEAN NOT NULL DEFAULT false,
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_sandbox_profiles_scope_key
    ON sandbox_profiles(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

ALTER TABLE sandboxes DROP CONSTRAINT IF EXISTS sandboxes_status_check;
ALTER TABLE sandboxes ADD CONSTRAINT sandboxes_status_check CHECK (
    status IN (
        'provisioning',
        'ready',
        'busy',
        'paused',
        'stopped',
        'stop_requested',
        'pause_requested',
        'unpause_requested',
        'restart_requested',
        'reset_requested',
        'recreate_requested',
        'destroy_requested',
        'destroyed',
        'error'
    )
);

ALTER TABLE sandboxes
    ADD COLUMN IF NOT EXISTS profile_id UUID REFERENCES sandbox_profiles(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS spec_hash TEXT,
    ADD COLUMN IF NOT EXISTS runtime_snapshot JSONB,
    ADD COLUMN IF NOT EXISTS last_stats JSONB,
    ADD COLUMN IF NOT EXISTS health_status TEXT NOT NULL DEFAULT 'unknown',
    ADD COLUMN IF NOT EXISTS idle_ttl_secs INT,
    ADD COLUMN IF NOT EXISTS auto_stop_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS last_probe_at TIMESTAMPTZ;

DROP INDEX IF EXISTS idx_sandboxes_pending_ops;
CREATE INDEX IF NOT EXISTS idx_sandboxes_pending_ops
    ON sandboxes(status, mode)
    WHERE status IN (
        'provisioning',
        'stop_requested',
        'pause_requested',
        'unpause_requested',
        'restart_requested',
        'reset_requested',
        'recreate_requested',
        'destroy_requested'
    );

CREATE TABLE IF NOT EXISTS sandbox_events (
    seq BIGSERIAL PRIMARY KEY,
    sandbox_id UUID NOT NULL REFERENCES sandboxes(id) ON DELETE CASCADE,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    event_type TEXT NOT NULL,
    level TEXT NOT NULL DEFAULT 'info' CHECK (level IN ('debug', 'info', 'warn', 'error')),
    message TEXT NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_sandbox_events_sbx_seq
    ON sandbox_events(sandbox_id, seq DESC);

CREATE TABLE IF NOT EXISTS sandbox_console_sessions (
    id UUID PRIMARY KEY,
    sandbox_id UUID NOT NULL REFERENCES sandboxes(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('terminal', 'logs', 'stats')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'active', 'closed', 'error')),
    cols INT NOT NULL DEFAULT 120,
    rows INT NOT NULL DEFAULT 32,
    shell TEXT NOT NULL DEFAULT '/bin/bash',
    requested_by UUID REFERENCES users(id),
    worker_id TEXT,
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_sandbox_console_sessions_status
    ON sandbox_console_sessions(status, created_at)
    WHERE status IN ('pending', 'active');

CREATE TABLE IF NOT EXISTS sandbox_console_frames (
    seq BIGSERIAL PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES sandbox_console_sessions(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('stdin', 'stdout', 'stderr', 'resize', 'signal', 'control')),
    data TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_sandbox_console_frames_session_seq
    ON sandbox_console_frames(session_id, seq ASC);

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS sandbox_overrides JSONB;
