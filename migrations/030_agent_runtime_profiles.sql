-- 030: Agent 节点独立运行时环境配置表（agent_runtime_profiles）

CREATE TABLE IF NOT EXISTS agent_runtime_profiles (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    spec_json JSONB NOT NULL,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_agent_runtime_profiles_scope_key
    ON agent_runtime_profiles(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

CREATE INDEX IF NOT EXISTS idx_agent_runtime_profiles_project
    ON agent_runtime_profiles(project_id);
