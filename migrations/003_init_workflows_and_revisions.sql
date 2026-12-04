-- 003: 工作流定义、通用蓝图与不可变发布修订版本表

CREATE TABLE IF NOT EXISTS workflows (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    is_blueprint BOOLEAN NOT NULL DEFAULT FALSE,
    extends_ref TEXT,
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published', 'archived')),
    current_revision INTEGER NOT NULL DEFAULT 1,
    published_revision INTEGER,
    source_toml TEXT NOT NULL,
    resolved_ir JSONB NOT NULL,
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_workflows_scope_key
    ON workflows(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

CREATE TABLE IF NOT EXISTS workflow_revisions (
    id UUID PRIMARY KEY,
    workflow_id UUID NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    source_toml TEXT NOT NULL,
    resolved_ir JSONB NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (workflow_id, revision)
);
