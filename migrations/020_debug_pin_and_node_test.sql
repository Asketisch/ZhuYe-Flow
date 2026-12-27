-- 020: Pin Data 调试输出钉住与单节点/分叉运行类型区分

CREATE TABLE IF NOT EXISTS workflow_pin_data (
    workflow_id UUID NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    source_run_id UUID REFERENCES runs(id) ON DELETE SET NULL,
    is_trimmed BOOLEAN NOT NULL DEFAULT FALSE,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (workflow_id, user_id, node_id)
);

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS run_kind TEXT NOT NULL DEFAULT 'standard';

-- 008 迁移已创建 runs.run_kind（默认 'workflow'），ADD COLUMN IF NOT EXISTS 不会更新既有默认值；
-- 须显式将默认值改为 'standard' 并回填既有行后再收紧 CHECK 约束，防止常规 INSERT 违约。
ALTER TABLE runs
    ALTER COLUMN run_kind SET DEFAULT 'standard';

UPDATE runs
    SET run_kind = 'standard'
    WHERE run_kind = 'workflow';

ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_run_kind_check;
ALTER TABLE runs ADD CONSTRAINT runs_run_kind_check CHECK (
    run_kind IN ('standard', 'single_node_debug', 'fork_replay')
);

CREATE INDEX IF NOT EXISTS idx_runs_kind ON runs(run_kind, created_at DESC);
