-- 013: 工作流管理 Agent 介入决策记录表

CREATE TABLE IF NOT EXISTS run_manager_interventions (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    trigger_kind TEXT NOT NULL CHECK (trigger_kind IN ('node_failed', 'workflow_completed')),
    trigger_node_id TEXT,
    trigger_node_attempt INTEGER,
    status TEXT NOT NULL CHECK (status IN ('running', 'decided', 'error', 'budget_exhausted')),
    harness TEXT NOT NULL,
    model TEXT,
    report_cache_uri TEXT,
    cached_report_count INTEGER NOT NULL DEFAULT 0,
    decision_action TEXT,
    decision_json JSONB,
    summary TEXT,
    next_steps JSONB NOT NULL DEFAULT '[]'::jsonb,
    triggered_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    usage JSONB NOT NULL DEFAULT '{}'::jsonb,
    error TEXT,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_run_manager_interventions_run
    ON run_manager_interventions(run_id, seq ASC);
