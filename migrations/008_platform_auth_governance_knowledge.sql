-- 008: 平台个人凭据、主机信任、业务域治理、项目入组申请、知识库连接器、静态预览、MR交付与协作通道

-- 1. 扩展用户个性化配置与 API Token 备份加密字段
ALTER TABLE users ADD COLUMN IF NOT EXISTS preferences_json JSONB NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE users ADD COLUMN IF NOT EXISTS github_token_sealed TEXT;
ALTER TABLE api_tokens ADD COLUMN IF NOT EXISTS description TEXT NOT NULL DEFAULT '';
ALTER TABLE api_tokens ADD COLUMN IF NOT EXISTS token_sealed TEXT;

CREATE TABLE IF NOT EXISTS user_git_credentials (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('ssh_key', 'http_token', 'github')),
    label TEXT NOT NULL,
    host TEXT NOT NULL DEFAULT '*',
    username TEXT NOT NULL DEFAULT 'git',
    public_key TEXT NOT NULL DEFAULT '',
    secret_sealed TEXT NOT NULL,
    key_version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_user_git_credentials_user ON user_git_credentials(user_id, kind);

CREATE TABLE IF NOT EXISTS platform_host_trust (
    id UUID PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('ssh', 'https')),
    host TEXT NOT NULL,
    port INTEGER NOT NULL DEFAULT 22,
    fingerprint TEXT NOT NULL DEFAULT '',
    pinned_cert_pem TEXT NOT NULL DEFAULT '',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (kind, host, port)
);

CREATE TABLE IF NOT EXISTS platform_settings (
    key TEXT PRIMARY KEY,
    value JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 2. 项目归档恢复、业务域分类与入组申请审批
CREATE TABLE IF NOT EXISTS business_domains (
    id UUID PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    owner_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

ALTER TABLE projects ADD COLUMN IF NOT EXISTS archived_at TIMESTAMPTZ;
ALTER TABLE projects ADD COLUMN IF NOT EXISTS business_domain_id UUID REFERENCES business_domains(id) ON DELETE SET NULL;

CREATE TABLE IF NOT EXISTS business_domain_assignments (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    business_domain_id UUID REFERENCES business_domains(id) ON DELETE SET NULL,
    assigned_by UUID REFERENCES users(id) ON DELETE SET NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_bd_assignments_project ON business_domain_assignments(project_id, created_at DESC);

CREATE TABLE IF NOT EXISTS project_join_requests (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    requester_user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    requested_role TEXT NOT NULL DEFAULT 'operator' CHECK (requested_role IN ('maintainer', 'operator', 'viewer')),
    reason TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected', 'withdrawn')),
    reviewer_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    review_note TEXT NOT NULL DEFAULT '',
    reviewed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_project_join_requests_proj ON project_join_requests(project_id, status, created_at DESC);

-- 3. 知识库连接器、检索审计及市场来源字段
ALTER TABLE skills ADD COLUMN IF NOT EXISTS source_slug TEXT;
ALTER TABLE skills ADD COLUMN IF NOT EXISTS source_version TEXT;
ALTER TABLE mcp_servers ADD COLUMN IF NOT EXISTS source_slug TEXT;

CREATE TABLE IF NOT EXISTS knowledge_connectors (
    id UUID PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('user', 'project', 'platform')),
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    owner_user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK (provider IN ('weknora', 'obsidian', 'notion', 'siyuan', 'feishu', 'local', 'mcp')),
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    base_url TEXT NOT NULL DEFAULT '',
    kb_id TEXT NOT NULL DEFAULT '',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    credentials_sealed TEXT,
    key_version INTEGER NOT NULL DEFAULT 1,
    last_check_status TEXT NOT NULL DEFAULT 'unchecked',
    last_checked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_knowledge_connectors_scope ON knowledge_connectors(scope, project_id, owner_user_id);

CREATE TABLE IF NOT EXISTS knowledge_usage_events (
    id UUID PRIMARY KEY,
    connector_id UUID NOT NULL REFERENCES knowledge_connectors(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE SET NULL,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    tool_name TEXT NOT NULL,
    query TEXT NOT NULL DEFAULT '',
    hit_count INTEGER NOT NULL DEFAULT 0,
    latency_ms INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'ok',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_knowledge_usage_connector ON knowledge_usage_events(connector_id, created_at DESC);

-- 4. Run 扩展执行目标/类型/接管人、静态产物预览、Issue 澄清与 MR 交付追踪
ALTER TABLE runs ADD COLUMN IF NOT EXISTS target_runner_id UUID;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS execution_pool TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE runs ADD COLUMN IF NOT EXISTS run_kind TEXT NOT NULL DEFAULT 'workflow';
ALTER TABLE runs ADD COLUMN IF NOT EXISTS assistant_session_id UUID;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS taken_over_by UUID REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE issues ADD COLUMN IF NOT EXISTS closed_at TIMESTAMPTZ;
ALTER TABLE issues ADD COLUMN IF NOT EXISTS clarification_summary TEXT NOT NULL DEFAULT '';
ALTER TABLE issues ADD COLUMN IF NOT EXISTS source TEXT NOT NULL DEFAULT 'manual';

CREATE TABLE IF NOT EXISTS run_previews (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL UNIQUE REFERENCES runs(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL DEFAULT '',
    source_path TEXT NOT NULL DEFAULT 'dist',
    index_file TEXT NOT NULL DEFAULT 'index.html',
    spa_fallback BOOLEAN NOT NULL DEFAULT TRUE,
    storage_prefix TEXT NOT NULL DEFAULT '',
    file_count INTEGER NOT NULL DEFAULT 0,
    total_bytes BIGINT NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'ready' CHECK (status IN ('building', 'ready', 'archived', 'failed', 'stopped')),
    dev_proxy_url TEXT,
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS mr_deliveries (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    issue_id UUID REFERENCES issues(id) ON DELETE SET NULL,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    repository_id UUID REFERENCES repositories(id) ON DELETE SET NULL,
    external_id TEXT NOT NULL DEFAULT '',
    mr_url TEXT NOT NULL,
    source_branch TEXT NOT NULL DEFAULT '',
    target_branch TEXT NOT NULL DEFAULT 'main',
    title TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'merged', 'closed', 'conflict')),
    merged_at TIMESTAMPTZ,
    author_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    last_synced_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_mr_deliveries_project ON mr_deliveries(project_id, status, created_at DESC);

CREATE TABLE IF NOT EXISTS issue_attachments (
    id UUID PRIMARY KEY,
    issue_id UUID NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    filename TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    storage_uri TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    uploaded_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 5. 通知机器人通道、投递记录与团队多人协作室
CREATE TABLE IF NOT EXISTS notification_bots (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    owner_user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    scope TEXT NOT NULL DEFAULT 'project' CHECK (scope IN ('project', 'personal', 'platform')),
    channel TEXT NOT NULL CHECK (channel IN ('wecom', 'feishu', 'dingtalk', 'webhook')),
    name TEXT NOT NULL,
    webhook_url_sealed TEXT NOT NULL,
    secret_sealed TEXT,
    key_version INTEGER NOT NULL DEFAULT 1,
    event_types JSONB NOT NULL DEFAULT '["run.waiting_approval","run.failed","run.succeeded"]'::jsonb,
    message_template TEXT NOT NULL DEFAULT '',
    write_approval TEXT NOT NULL DEFAULT 'confirm' CHECK (write_approval IN ('readonly', 'auto', 'confirm')),
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS notification_deliveries (
    id UUID PRIMARY KEY,
    bot_id UUID NOT NULL REFERENCES notification_bots(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE SET NULL,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    event_type TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sent', 'failed')),
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    response_code INTEGER,
    response_body TEXT NOT NULL DEFAULT '',
    attempt_count INTEGER NOT NULL DEFAULT 0,
    next_retry_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_notification_deliveries_bot ON notification_deliveries(bot_id, created_at DESC);

CREATE TABLE IF NOT EXISTS team_rooms (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    topic TEXT NOT NULL DEFAULT '',
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    archived_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS room_messages (
    id UUID PRIMARY KEY,
    room_id UUID NOT NULL REFERENCES team_rooms(id) ON DELETE CASCADE,
    sender_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    sender_type TEXT NOT NULL DEFAULT 'user' CHECK (sender_type IN ('user', 'assistant', 'system')),
    content TEXT NOT NULL,
    refs_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    artifacts_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_room_messages_room ON room_messages(room_id, created_at ASC);
