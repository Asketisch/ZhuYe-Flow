-- 019: 多态责任人（用户 / Agent 角色 / 协作组）、自定义状态映射、看板交接规则与自唤醒

ALTER TABLE issues
    ADD COLUMN IF NOT EXISTS assignee_type TEXT NOT NULL DEFAULT 'user',
    ADD COLUMN IF NOT EXISTS assignee_ref_id UUID,
    ADD COLUMN IF NOT EXISTS return_to_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS origin_type TEXT,
    ADD COLUMN IF NOT EXISTS origin_id UUID;

ALTER TABLE issues DROP CONSTRAINT IF EXISTS issues_assignee_type_check;
ALTER TABLE issues ADD CONSTRAINT issues_assignee_type_check CHECK (
    assignee_type IN ('user', 'agent_role', 'squad')
);

UPDATE issues
SET assignee_ref_id = assignee_id
WHERE assignee_ref_id IS NULL AND assignee_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_issues_assignee_poly
    ON issues(project_id, assignee_type, assignee_ref_id);

CREATE TABLE IF NOT EXISTS project_issue_statuses (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    label TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN ('unstarted', 'started', 'done', 'closed')),
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (project_id, key)
);

CREATE TABLE IF NOT EXISTS issue_handoff_rules (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    from_status TEXT NOT NULL,
    to_status TEXT NOT NULL,
    target_workflow_id UUID REFERENCES workflows(id) ON DELETE SET NULL,
    handler_role_id UUID REFERENCES agent_roles(id) ON DELETE SET NULL,
    auto_dispatch_confirm BOOLEAN NOT NULL DEFAULT TRUE,
    next_status TEXT,
    back_status TEXT,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (project_id, from_status, to_status)
);

CREATE TABLE IF NOT EXISTS issue_wakeups (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    issue_id UUID NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('event', 'at', 'every', 'cron')),
    schedule_expr TEXT,
    next_fire_at TIMESTAMPTZ,
    target_role_id UUID REFERENCES agent_roles(id) ON DELETE SET NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    revision INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'completed', 'cancelled')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_issue_wakeups_due
    ON issue_wakeups(next_fire_at)
    WHERE status = 'active';

CREATE TABLE IF NOT EXISTS issue_wakeup_receipts (
    wakeup_id UUID NOT NULL REFERENCES issue_wakeups(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    fire_bucket TEXT NOT NULL,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    fired_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (wakeup_id, revision, fire_bucket)
);
