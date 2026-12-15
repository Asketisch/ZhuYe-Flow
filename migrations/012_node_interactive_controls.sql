-- 012: 全节点交互式控制（暂停断点、结构化等待输入、前置节点跳转与 Git Checkpoint）

-- 1. 扩展 runs 状态集合与控制字段
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_status_check;
ALTER TABLE runs ADD CONSTRAINT runs_status_check
    CHECK (status IN ('queued', 'running', 'paused', 'waiting_input', 'waiting_approval', 'succeeded', 'failed', 'cancelled'));

ALTER TABLE runs ADD COLUMN IF NOT EXISTS pause_mode TEXT NOT NULL DEFAULT 'after_current'
    CHECK (pause_mode IN ('after_current', 'immediate'));
ALTER TABLE runs ADD COLUMN IF NOT EXISTS runtime_breakpoints JSONB NOT NULL DEFAULT '{"before":[],"after":[]}'::jsonb;
ALTER TABLE runs ADD COLUMN IF NOT EXISTS pending_jump JSONB;

-- 2. 扩展 node_runs 状态集合与交互阶段、Git Checkpoint
ALTER TABLE node_runs DROP CONSTRAINT IF EXISTS node_runs_status_check;
ALTER TABLE node_runs ADD CONSTRAINT node_runs_status_check
    CHECK (status IN ('pending', 'running', 'paused', 'waiting_input', 'waiting_approval', 'succeeded', 'failed', 'skipped', 'reworked', 'cancelled'));

ALTER TABLE node_runs ADD COLUMN IF NOT EXISTS interaction_phase TEXT;
ALTER TABLE node_runs ADD COLUMN IF NOT EXISTS git_head_sha TEXT;

-- 3. 扩展 approvals 为统一节点交互表（Approval / Structured Input / Breakpoint）
ALTER TABLE approvals DROP CONSTRAINT IF EXISTS approvals_status_check;
ALTER TABLE approvals ADD CONSTRAINT approvals_status_check
    CHECK (status IN ('pending', 'approved', 'guided', 'rejected', 'submitted', 'continued', 'jumped', 'cancelled'));

ALTER TABLE approvals ADD COLUMN IF NOT EXISTS interaction_kind TEXT NOT NULL DEFAULT 'approval'
    CHECK (interaction_kind IN ('approval', 'input', 'breakpoint'));
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS interaction_phase TEXT NOT NULL DEFAULT 'during'
    CHECK (interaction_phase IN ('before', 'during', 'after'));
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS input_schema JSONB NOT NULL DEFAULT '[]'::jsonb;
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS input_values JSONB NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE approvals ADD COLUMN IF NOT EXISTS node_attempt INTEGER NOT NULL DEFAULT 1;

CREATE INDEX IF NOT EXISTS idx_approvals_run_node_pending
    ON approvals(run_id, node_id, status) WHERE status = 'pending';
