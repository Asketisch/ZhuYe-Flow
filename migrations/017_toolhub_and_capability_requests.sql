-- 017: 内置 ToolHub 工具目录、不可变版本、项目治理策略与动态能力扩展需求表

-- 1. 扩展 runs 与 node_runs 状态集合，增加 waiting_capability（等待独立造工具工作流完成）
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_status_check;
ALTER TABLE runs ADD CONSTRAINT runs_status_check
    CHECK (status IN (
        'queued',
        'running',
        'paused',
        'waiting_input',
        'waiting_approval',
        'waiting_capability',
        'succeeded',
        'failed',
        'cancelled'
    ));

ALTER TABLE node_runs DROP CONSTRAINT IF EXISTS node_runs_status_check;
ALTER TABLE node_runs ADD CONSTRAINT node_runs_status_check
    CHECK (status IN (
        'pending',
        'running',
        'paused',
        'waiting_input',
        'waiting_approval',
        'waiting_capability',
        'succeeded',
        'failed',
        'skipped',
        'reworked',
        'cancelled'
    ));

-- 2. 内置 ToolHub 工具主表（支持项目私有、跨项目共享与平台内置）
CREATE TABLE IF NOT EXISTS toolhub_tools (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL DEFAULT 'general',
    tags JSONB NOT NULL DEFAULT '[]'::jsonb,
    runtime_kind TEXT NOT NULL CHECK (runtime_kind IN ('script', 'http_template', 'composite', 'mcp_adapter', 'wasm')),
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'in_review', 'verified', 'published', 'deprecated')),
    latest_version TEXT NOT NULL DEFAULT '0.1.0',
    published_version TEXT,
    spec_json JSONB NOT NULL,
    risk_level TEXT NOT NULL DEFAULT 'medium' CHECK (risk_level IN ('low', 'medium', 'high')),
    readonly BOOLEAN NOT NULL DEFAULT FALSE,
    shared BOOLEAN NOT NULL DEFAULT FALSE,
    is_builtin BOOLEAN NOT NULL DEFAULT FALSE,
    usage_count BIGINT NOT NULL DEFAULT 0,
    success_count BIGINT NOT NULL DEFAULT 0,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_toolhub_tools_scope_key
    ON toolhub_tools(COALESCE(project_id, '00000000-0000-0000-0000-000000000000'::uuid), key);

CREATE INDEX IF NOT EXISTS idx_toolhub_tools_project_status
    ON toolhub_tools(project_id, status, runtime_kind, updated_at DESC);

-- 3. ToolHub 不可变版本快照与测试报告表
CREATE TABLE IF NOT EXISTS toolhub_versions (
    id UUID PRIMARY KEY,
    tool_id UUID NOT NULL REFERENCES toolhub_tools(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    spec_json JSONB NOT NULL,
    artifact_uri TEXT,
    artifact_sha256 TEXT,
    test_report JSONB NOT NULL DEFAULT '{}'::jsonb,
    changelog TEXT NOT NULL DEFAULT '',
    source_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    published_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tool_id, version)
);

CREATE INDEX IF NOT EXISTS idx_toolhub_versions_tool_created
    ON toolhub_versions(tool_id, created_at DESC);

-- 4. 项目级 ToolHub 治理与审批策略表
CREATE TABLE IF NOT EXISTS toolhub_policies (
    project_id UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    auto_publish_on_green BOOLEAN NOT NULL DEFAULT FALSE,
    require_plan_approval BOOLEAN NOT NULL DEFAULT TRUE,
    allow_wasm BOOLEAN NOT NULL DEFAULT TRUE,
    allow_network_tools BOOLEAN NOT NULL DEFAULT TRUE,
    default_forge_workflow_key TEXT NOT NULL DEFAULT 'builtin-tool-forge',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 5. 动态能力扩展需求与独立造工具工作流关联表
CREATE TABLE IF NOT EXISTS capability_requests (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    origin_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    origin_node_id TEXT,
    origin_attempt INTEGER,
    mode TEXT NOT NULL DEFAULT 'wait_and_resume' CHECK (mode IN ('wait_and_resume', 'async')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'forging', 'reused', 'completed', 'rejected', 'failed', 'cancelled')),
    title TEXT NOT NULL,
    desired_tool_key TEXT,
    request_payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    forge_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    resolved_tool_key TEXT,
    resolved_tool_version TEXT,
    resolution_note TEXT,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_cap_req_project_created
    ON capability_requests(project_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_cap_req_forge_run
    ON capability_requests(forge_run_id)
    WHERE forge_run_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_cap_req_origin_run
    ON capability_requests(origin_run_id, status)
    WHERE origin_run_id IS NOT NULL;
