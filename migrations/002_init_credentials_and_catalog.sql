-- 002: 三级加密凭据保险箱与可复用资产目录（Roles / Skills / MCP Servers）

CREATE TABLE IF NOT EXISTS credentials (
    id UUID PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('user_personal', 'project_shared', 'platform_shared')),
    owner_user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    key_version INTEGER NOT NULL DEFAULT 1,
    encrypted_payload BYTEA NOT NULL,
    masked_preview TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_cred_personal
    ON credentials(owner_user_id, name) WHERE scope = 'user_personal';
CREATE UNIQUE INDEX IF NOT EXISTS uidx_cred_project
    ON credentials(project_id, name) WHERE scope = 'project_shared';
CREATE UNIQUE INDEX IF NOT EXISTS uidx_cred_platform
    ON credentials(name) WHERE scope = 'platform_shared';

CREATE TABLE IF NOT EXISTS agent_roles (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    default_harness TEXT,
    default_model TEXT,
    default_effort TEXT,
    spec_json JSONB NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_agent_roles_scope_key
    ON agent_roles(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

CREATE TABLE IF NOT EXISTS skills (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_skills_scope_key
    ON skills(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

CREATE TABLE IF NOT EXISTS mcp_servers (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    spec_json JSONB NOT NULL,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_mcp_scope_key
    ON mcp_servers(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);
