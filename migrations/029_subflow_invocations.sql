-- 029: 通用子工作流异步挂起与唤醒协调表（subflow_invocations）

-- 1. 扩展 runs 与 node_runs 状态集合，增加 waiting_subflow
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_status_check;
ALTER TABLE runs ADD CONSTRAINT runs_status_check
    CHECK (status IN (
        'queued',
        'running',
        'paused',
        'waiting_input',
        'waiting_approval',
        'waiting_capability',
        'waiting_subflow',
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
        'waiting_subflow',
        'succeeded',
        'failed',
        'skipped',
        'reworked',
        'cancelled'
    ));

-- 2. 通用子工作流调用关联表（支撑任意工作流挂起父流、运行子流、结束后自动唤醒父流）
CREATE TABLE IF NOT EXISTS subflow_invocations (
    id UUID PRIMARY KEY,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    parent_run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    parent_node_id TEXT NOT NULL,
    parent_attempt INT NOT NULL DEFAULT 1,
    -- 触发来源：static_node / dynamic_agent / manager
    source_kind TEXT NOT NULL DEFAULT 'static_node'
        CHECK (source_kind IN ('static_node', 'dynamic_agent', 'manager')),
    child_workflow_key TEXT NOT NULL,
    child_version_pin INT,
    child_run_id UUID NOT NULL UNIQUE REFERENCES runs(id) ON DELETE CASCADE,
    wait_and_resume BOOLEAN NOT NULL DEFAULT TRUE,
    on_failure TEXT NOT NULL DEFAULT 'fail'
        CHECK (on_failure IN ('fail', 'fallback_approval', 'continue_with_error')),
    sandbox_policy TEXT NOT NULL DEFAULT 'isolate'
        CHECK (sandbox_policy IN ('isolate', 'share_parent', 'seed_from_parent')),
    output_mapping JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'running'
        CHECK (status IN ('running', 'succeeded', 'failed', 'cancelled', 'fallback_approval')),
    result_summary JSONB,
    error_message TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_subflow_inv_parent
    ON subflow_invocations(parent_run_id, status);
CREATE INDEX IF NOT EXISTS idx_subflow_inv_parent_node
    ON subflow_invocations(parent_run_id, parent_node_id);
