-- 007: 工程规则资产、角色版本历史、Git 代码仓库绑定、需求工作项与工作区远程协同操作

-- 1. 工程规则资产目录（支持优先级排序与跨项目共享）
CREATE TABLE IF NOT EXISTS catalog_rules (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL DEFAULT '',
    priority INTEGER NOT NULL DEFAULT 100,
    shared BOOLEAN NOT NULL DEFAULT FALSE,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_catalog_rules_scope_key
    ON catalog_rules(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

-- 2. 现有资产目录补充跨项目共享标记与角色历史版本表
ALTER TABLE agent_roles ADD COLUMN IF NOT EXISTS shared BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE skills ADD COLUMN IF NOT EXISTS shared BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE skills ADD COLUMN IF NOT EXISTS files_json JSONB NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE mcp_servers ADD COLUMN IF NOT EXISTS shared BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE workflows ADD COLUMN IF NOT EXISTS shared BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE IF NOT EXISTS agent_role_revisions (
    id UUID PRIMARY KEY,
    role_id UUID NOT NULL REFERENCES agent_roles(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    spec_json JSONB NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (role_id, revision)
);

-- 3. 项目级 Git 代码仓库注册表
CREATE TABLE IF NOT EXISTS repositories (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    repo_url TEXT NOT NULL,
    default_branch TEXT NOT NULL DEFAULT 'main',
    work_branch_prefix TEXT NOT NULL DEFAULT 'flow/',
    credential_id UUID REFERENCES credentials(id) ON DELETE SET NULL,
    local_path TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_repositories_project_name
    ON repositories(project_id, name);

CREATE INDEX IF NOT EXISTS idx_repositories_project
    ON repositories(project_id, updated_at DESC);

-- 4. Run 关联代码仓库与工作分支上下文
ALTER TABLE runs ADD COLUMN IF NOT EXISTS repository_id UUID REFERENCES repositories(id) ON DELETE SET NULL;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS base_branch TEXT;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS work_branch TEXT;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS git_commit_sha TEXT;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS issue_id UUID;

-- 5. 团队需求工作项（绑定工作流、代码仓库与最新交付 Run）
CREATE TABLE IF NOT EXISTS issues (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    seq_num INTEGER NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'todo' CHECK (
        status IN ('backlog', 'todo', 'in_progress', 'in_review', 'done', 'blocked', 'cancelled')
    ),
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (
        priority IN ('low', 'medium', 'high', 'urgent')
    ),
    workflow_id UUID REFERENCES workflows(id) ON DELETE SET NULL,
    repository_id UUID REFERENCES repositories(id) ON DELETE SET NULL,
    base_branch TEXT,
    latest_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    delivery_url TEXT,
    assignee_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (project_id, seq_num)
);

CREATE INDEX IF NOT EXISTS idx_issues_project_status
    ON issues(project_id, status, updated_at DESC);

CREATE TABLE IF NOT EXISTS issue_comments (
    id UUID PRIMARY KEY,
    issue_id UUID NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    author_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    body TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 6. 控制面与执行面之间解耦的工作区远程协同操作队列（文件浏览/编辑/Diff/诊断执行/仓库探测）
CREATE TABLE IF NOT EXISTS workspace_ops (
    id UUID PRIMARY KEY,
    target_type TEXT NOT NULL CHECK (target_type IN ('run', 'sandbox', 'repository', 'mcp')),
    target_id UUID NOT NULL,
    op TEXT NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'succeeded', 'failed')),
    result JSONB,
    error TEXT,
    requested_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_workspace_ops_pending
    ON workspace_ops(status, created_at)
    WHERE status = 'pending';
