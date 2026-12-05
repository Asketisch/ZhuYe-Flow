-- 009: 远程执行机 Runners、AI 对话工作台会话、AI 定时任务市场、Run 质量评估与 RSI 资产进化

-- 1. 远程执行机绑定码、Runner 节点与异步控制任务队列
CREATE TABLE IF NOT EXISTS runner_bind_codes (
    id UUID PRIMARY KEY,
    code_hash TEXT NOT NULL UNIQUE,
    code_prefix TEXT NOT NULL,
    owner_user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    label TEXT NOT NULL DEFAULT '',
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS runners (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    hostname TEXT NOT NULL DEFAULT '',
    os_arch TEXT NOT NULL DEFAULT '',
    owner_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    project_id UUID REFERENCES projects(id) ON DELETE SET NULL,
    shared_project_ids JSONB NOT NULL DEFAULT '[]'::jsonb,
    is_cloud_pool BOOLEAN NOT NULL DEFAULT FALSE,
    status TEXT NOT NULL DEFAULT 'online' CHECK (status IN ('online', 'offline', 'draining', 'disabled')),
    run_limit INTEGER NOT NULL DEFAULT 4,
    active_runs INTEGER NOT NULL DEFAULT 0,
    allow_privileged_sandbox BOOLEAN NOT NULL DEFAULT FALSE,
    capabilities_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    runtimes_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    labels_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    token_hash TEXT NOT NULL UNIQUE,
    last_heartbeat_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_runners_owner_status ON runners(owner_user_id, status);

CREATE TABLE IF NOT EXISTS runner_tasks (
    id UUID PRIMARY KEY,
    runner_id UUID NOT NULL REFERENCES runners(id) ON DELETE CASCADE,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    action TEXT NOT NULL CHECK (
        action IN ('cleanup_run', 'archive_preview', 'pull_work_branch', 'push_work_branch', 'integrate', 'align_baseline', 'probe_runtimes', 'exec_run')
    ),
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    result JSONB NOT NULL DEFAULT '{}'::jsonb,
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_runner_tasks_poll ON runner_tasks(runner_id, status, created_at ASC);

-- 2. AI 对话工作台会话、消息流、生成式 Steer/审批与附件
CREATE TABLE IF NOT EXISTS assistant_sessions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL DEFAULT '新对话',
    repository_id UUID REFERENCES repositories(id) ON DELETE SET NULL,
    base_branch TEXT,
    workspace_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    executor_id TEXT NOT NULL DEFAULT 'zhuye',
    model TEXT NOT NULL DEFAULT '',
    reasoning_effort TEXT NOT NULL DEFAULT 'medium',
    permission_mode TEXT NOT NULL DEFAULT 'auto' CHECK (permission_mode IN ('auto', 'confirm', 'plan')),
    total_input_tokens BIGINT NOT NULL DEFAULT 0,
    total_output_tokens BIGINT NOT NULL DEFAULT 0,
    total_cost_usd DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    archived_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_assistant_sessions_user ON assistant_sessions(user_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS assistant_messages (
    id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES assistant_sessions(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system', 'tool')),
    content TEXT NOT NULL DEFAULT '',
    executor_id TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    refs_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    activity_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    assets_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    token_usage_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'completed' CHECK (status IN ('completed', 'streaming', 'cancelled', 'failed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_assistant_messages_session ON assistant_messages(session_id, created_at ASC);

CREATE TABLE IF NOT EXISTS assistant_generations (
    id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES assistant_sessions(id) ON DELETE CASCADE,
    user_message_id UUID REFERENCES assistant_messages(id) ON DELETE SET NULL,
    assistant_message_id UUID REFERENCES assistant_messages(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('queued', 'running', 'waiting_confirm', 'completed', 'cancelled', 'failed')),
    steer_text TEXT,
    approval_payload JSONB,
    approved_decision TEXT,
    error TEXT,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS assistant_attachments (
    id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES assistant_sessions(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    filename TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT 'application/octet-stream',
    storage_uri TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 3. AI 直达定时任务扩展、执行审计记录与共享定时任务市场
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS task_mode TEXT NOT NULL DEFAULT 'workflow';
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS prompt_template TEXT NOT NULL DEFAULT '';
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS assistant_executor TEXT;
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS assistant_model TEXT;
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS timeout_minutes INTEGER NOT NULL DEFAULT 15;
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS parameters_json JSONB NOT NULL DEFAULT '[]'::jsonb;
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS notification_bot_ids JSONB NOT NULL DEFAULT '[]'::jsonb;
ALTER TABLE schedules ADD COLUMN IF NOT EXISTS source_shared_id UUID;

CREATE TABLE IF NOT EXISTS schedule_job_executions (
    id UUID PRIMARY KEY,
    schedule_id UUID NOT NULL REFERENCES schedules(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    task_mode TEXT NOT NULL DEFAULT 'workflow',
    status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'succeeded', 'failed', 'timed_out')),
    summary TEXT NOT NULL DEFAULT '',
    output_text TEXT NOT NULL DEFAULT '',
    notification_status TEXT NOT NULL DEFAULT 'none',
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_schedule_execs_sched ON schedule_job_executions(schedule_id, created_at DESC);

CREATE TABLE IF NOT EXISTS shared_schedule_tasks (
    id UUID PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL DEFAULT 'automation',
    tags_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    cron_expr TEXT NOT NULL,
    task_mode TEXT NOT NULL DEFAULT 'ai_prompt' CHECK (task_mode IN ('workflow', 'ai_prompt')),
    prompt_template TEXT NOT NULL DEFAULT '',
    workflow_key TEXT NOT NULL DEFAULT '',
    parameters_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    author_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    latest_version INTEGER NOT NULL DEFAULT 1,
    install_count INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS shared_schedule_versions (
    id UUID PRIMARY KEY,
    shared_task_id UUID NOT NULL REFERENCES shared_schedule_tasks(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    spec_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    changelog TEXT NOT NULL DEFAULT '',
    published_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (shared_task_id, version)
);

-- 4. Run 质量评估与 RSI（自我进化）诊断提案台
CREATE TABLE IF NOT EXISTS run_evaluations (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL UNIQUE REFERENCES runs(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    overall_score DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    grade TEXT NOT NULL DEFAULT 'B',
    dimensions_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    deterministic_facts_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    summary TEXT NOT NULL DEFAULT '',
    recommendations_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    applied_recommendations_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    evaluated_by TEXT NOT NULL DEFAULT 'deterministic',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS evolution_findings (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    asset_kind TEXT NOT NULL CHECK (asset_kind IN ('agent_role', 'rule', 'workflow')),
    asset_id UUID,
    source_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    severity TEXT NOT NULL DEFAULT 'medium' CHECK (severity IN ('low', 'medium', 'high', 'critical')),
    category TEXT NOT NULL DEFAULT 'quality',
    title TEXT NOT NULL,
    evidence_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'proposed', 'resolved', 'dismissed')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS evolution_proposals (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    finding_id UUID REFERENCES evolution_findings(id) ON DELETE SET NULL,
    asset_kind TEXT NOT NULL CHECK (asset_kind IN ('agent_role', 'rule', 'workflow')),
    asset_id UUID,
    asset_name TEXT NOT NULL DEFAULT '',
    level INTEGER NOT NULL DEFAULT 2 CHECK (level BETWEEN 0 AND 3),
    status TEXT NOT NULL DEFAULT 'drafting' CHECK (
        status IN ('drafting', 'validating', 'pending_review', 'canary', 'released', 'rolled_back', 'rejected')
    ),
    rationale TEXT NOT NULL DEFAULT '',
    diff_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    patch_content TEXT NOT NULL DEFAULT '',
    baseline_metrics_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    replay_metrics_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    replay_run_ids JSONB NOT NULL DEFAULT '[]'::jsonb,
    canary_percent INTEGER NOT NULL DEFAULT 0,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    approved_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_evolution_proposals_proj ON evolution_proposals(project_id, status, created_at DESC);
