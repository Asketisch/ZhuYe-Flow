-- 021: 探索对话 ↔ SOP 工作区双向租约交接、主动提议过期与路由角色指纹

CREATE TABLE IF NOT EXISTS workspace_handoff_jobs (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('conversation', 'run')),
    source_id UUID NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('conversation', 'run')),
    target_id UUID,
    sandbox_id UUID REFERENCES sandboxes(id) ON DELETE SET NULL,
    lease_token TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (
        status IN ('pending', 'active', 'completed', 'expired', 'released', 'failed')
    ),
    metadata_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    expires_at TIMESTAMPTZ NOT NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_workspace_handoff_sandbox
    ON workspace_handoff_jobs(sandbox_id, status);

ALTER TABLE assistant_generations
    ADD COLUMN IF NOT EXISTS proposal_timing TEXT,
    ADD COLUMN IF NOT EXISTS proposal_expires_at TIMESTAMPTZ;

ALTER TABLE assistant_generations DROP CONSTRAINT IF EXISTS assistant_generations_proposal_timing_check;
ALTER TABLE assistant_generations ADD CONSTRAINT assistant_generations_proposal_timing_check CHECK (
    proposal_timing IS NULL OR proposal_timing IN ('start', 'end')
);

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS routing_role_fingerprints JSONB NOT NULL DEFAULT '{}'::jsonb;
