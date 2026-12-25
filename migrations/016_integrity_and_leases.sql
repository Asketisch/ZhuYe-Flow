-- 016: 数据完整性修复、分布式 Lease 租约列与热点查询索引补齐
-- 1. 解除 pricing_change_log.pricing_id 对 model_pricing(id) 的外键约束，避免删除费率时级联抹除审计历史或因插入 delete 审计触发外键违约；
-- 2. 为 sandboxes / workspace_ops / sandbox_console_sessions / runner_tasks 补充 lease_until 租约截止时间，防止执行进程异常崩溃后任务永久滞留；
-- 3. 清理 011 迁移重复索引，补齐 runs / schedules / api_tokens / webhooks / user_sessions 高频查询索引。

DO $$
DECLARE
    fk_name TEXT;
BEGIN
    FOR fk_name IN
        SELECT conname
        FROM pg_constraint
        WHERE conrelid = 'pricing_change_log'::regclass
          AND contype = 'f'
          AND confrelid = 'model_pricing'::regclass
    LOOP
        EXECUTE format('ALTER TABLE pricing_change_log DROP CONSTRAINT IF EXISTS %I', fk_name);
    END LOOP;
END $$;

ALTER TABLE sandboxes ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
ALTER TABLE workspace_ops ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
ALTER TABLE sandbox_console_sessions ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
ALTER TABLE runner_tasks ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;

-- 清理 011 迁移中与 uq_workflows_endpoint_name 重复的索引
DROP INDEX IF EXISTS idx_workflows_endpoint_lookup;

-- 补齐高频关联与清理查询索引
CREATE INDEX IF NOT EXISTS idx_runs_parent_run_id
    ON runs(parent_run_id) WHERE parent_run_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_runs_workflow_id
    ON runs(workflow_id);
CREATE INDEX IF NOT EXISTS idx_schedules_due
    ON schedules(enabled, next_run_at) WHERE enabled = TRUE;
CREATE INDEX IF NOT EXISTS idx_api_tokens_user_id
    ON api_tokens(user_id);
CREATE INDEX IF NOT EXISTS idx_webhooks_project_id
    ON webhooks(project_id);
CREATE INDEX IF NOT EXISTS idx_user_sessions_expires_at
    ON user_sessions(expires_at);
