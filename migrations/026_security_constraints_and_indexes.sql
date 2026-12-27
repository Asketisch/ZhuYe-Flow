-- 026: 安全约束、唯一索引、业务 CHECK 与高频查询索引补齐

-- 0. 修正 008/020 迁移冲突：008 将 run_kind 默认设为 'workflow'，而 020 仅新增了不含 'workflow' 的 CHECK
UPDATE runs SET run_kind = 'standard' WHERE run_kind = 'workflow';
ALTER TABLE runs ALTER COLUMN run_kind SET DEFAULT 'standard';
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_run_kind_check;
ALTER TABLE runs ADD CONSTRAINT runs_run_kind_check CHECK (
    run_kind IN ('standard', 'workflow', 'single_node_debug', 'fork_replay')
);

-- 1. 防止并发创建同一沙箱的多个活动交接租约（配合仓储层冲突转 Conflict）
CREATE UNIQUE INDEX IF NOT EXISTS uq_workspace_handoff_active_sandbox
    ON workspace_handoff_jobs(sandbox_id)
    WHERE sandbox_id IS NOT NULL AND status IN ('pending', 'active');

-- 2. 业务 CHECK 约束（避免非法日期区间、自关联与自重复指向）
ALTER TABLE issue_cycles DROP CONSTRAINT IF EXISTS issue_cycles_date_order_check;
ALTER TABLE issue_cycles ADD CONSTRAINT issue_cycles_date_order_check
    CHECK (end_date >= start_date);

ALTER TABLE issue_modules DROP CONSTRAINT IF EXISTS issue_modules_date_order_check;
ALTER TABLE issue_modules ADD CONSTRAINT issue_modules_date_order_check
    CHECK (target_date IS NULL OR start_date IS NULL OR target_date >= start_date);

ALTER TABLE issue_relations DROP CONSTRAINT IF EXISTS issue_relations_no_self_check;
ALTER TABLE issue_relations ADD CONSTRAINT issue_relations_no_self_check
    CHECK (src_issue_id <> dst_issue_id);

ALTER TABLE issue_triage_items DROP CONSTRAINT IF EXISTS issue_triage_items_no_self_dup_check;
ALTER TABLE issue_triage_items ADD CONSTRAINT issue_triage_items_no_self_dup_check
    CHECK (duplicate_of_issue_id IS NULL OR duplicate_of_issue_id <> issue_id);

-- 3. 通知/Webhook 派发幂等去重表（防止 Worker 崩溃重试重复推送）
CREATE TABLE IF NOT EXISTS notification_dispatch_dedupe (
    dedupe_key TEXT PRIMARY KEY,
    run_id UUID REFERENCES runs(id) ON DELETE CASCADE,
    bot_id UUID REFERENCES notification_bots(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_notification_dispatch_dedupe_run
    ON notification_dispatch_dedupe(run_id);

-- 4. 补齐路线图与协作表高频查询索引
CREATE INDEX IF NOT EXISTS idx_workspace_handoff_project_created
    ON workspace_handoff_jobs(project_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_issue_wakeups_issue
    ON issue_wakeups(issue_id);

CREATE INDEX IF NOT EXISTS idx_issue_relations_project_active
    ON issue_relations(project_id, deleted_at);

CREATE INDEX IF NOT EXISTS idx_issue_relations_dst
    ON issue_relations(dst_issue_id);

CREATE INDEX IF NOT EXISTS idx_issue_cycles_project
    ON issue_cycles(project_id);

CREATE INDEX IF NOT EXISTS idx_cycle_issues_issue
    ON cycle_issues(issue_id);

CREATE INDEX IF NOT EXISTS idx_issue_modules_project
    ON issue_modules(project_id);

CREATE INDEX IF NOT EXISTS idx_module_issues_issue
    ON module_issues(issue_id);

CREATE INDEX IF NOT EXISTS idx_issue_label_map_label
    ON issue_label_map(label_id);

CREATE INDEX IF NOT EXISTS idx_issue_views_project
    ON issue_views(project_id);
