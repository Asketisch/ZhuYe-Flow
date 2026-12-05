-- 006: 常驻沙盒与即用即销毁沙盒环境管理表

CREATE TABLE IF NOT EXISTS sandboxes (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('persistent', 'ephemeral')),
    driver TEXT NOT NULL DEFAULT 'auto',
    status TEXT NOT NULL DEFAULT 'provisioning' CHECK (
        status IN (
            'provisioning',
            'ready',
            'busy',
            'stopped',
            'stop_requested',
            'reset_requested',
            'destroy_requested',
            'destroyed',
            'error'
        )
    ),
    image TEXT,
    workspace_path TEXT,
    container_name TEXT,
    container_id TEXT,
    source_sandbox_id UUID REFERENCES sandboxes(id) ON DELETE SET NULL,
    bound_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    active_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    worker_id TEXT,
    spec_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    last_error TEXT,
    last_used_at TIMESTAMPTZ,
    destroyed_at TIMESTAMPTZ,
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_sandboxes_persistent_scope_key
    ON sandboxes(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key)
    WHERE mode = 'persistent' AND status <> 'destroyed';

CREATE UNIQUE INDEX IF NOT EXISTS uidx_sandboxes_ephemeral_run
    ON sandboxes(bound_run_id)
    WHERE mode = 'ephemeral' AND bound_run_id IS NOT NULL AND status <> 'destroyed';

CREATE INDEX IF NOT EXISTS idx_sandboxes_project_mode
    ON sandboxes(project_id, mode, status);

CREATE INDEX IF NOT EXISTS idx_sandboxes_pending_ops
    ON sandboxes(status, mode)
    WHERE status IN ('provisioning', 'stop_requested', 'reset_requested', 'destroy_requested');

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS sandbox_id UUID REFERENCES sandboxes(id) ON DELETE SET NULL;
