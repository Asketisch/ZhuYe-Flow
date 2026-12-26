-- 018: 分诊隔离队列、结构化澄清提问卡片与审批优雅跳过状态

-- 1. 扩展 approvals 状态约束，新增 ignored（优雅跳过当前节点而不标记失败）
ALTER TABLE approvals DROP CONSTRAINT IF EXISTS approvals_status_check;
ALTER TABLE approvals ADD CONSTRAINT approvals_status_check
    CHECK (status IN ('pending', 'approved', 'guided', 'rejected', 'submitted', 'continued', 'jumped', 'ignored', 'cancelled'));

-- 2. 扩展 issues 状态约束，新增 triage（与主看板同表存储但默认隔离）
ALTER TABLE issues DROP CONSTRAINT IF EXISTS issues_status_check;
ALTER TABLE issues ADD CONSTRAINT issues_status_check
    CHECK (status IN ('triage', 'backlog', 'todo', 'in_progress', 'in_review', 'done', 'blocked', 'cancelled'));

-- 3. 分诊队列元数据表（保存来源、暂缓唤醒时间、重复指向与建议载荷）
CREATE TABLE IF NOT EXISTS issue_triage_items (
    issue_id UUID PRIMARY KEY REFERENCES issues(id) ON DELETE CASCADE,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    triage_status TEXT NOT NULL DEFAULT 'pending' CHECK (
        triage_status IN ('pending', 'accepted', 'declined', 'snoozed', 'duplicate')
    ),
    source TEXT NOT NULL DEFAULT 'manual',
    external_ref TEXT,
    duplicate_of_issue_id UUID REFERENCES issues(id) ON DELETE SET NULL,
    snoozed_until TIMESTAMPTZ,
    suggestions_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    decided_by UUID REFERENCES users(id) ON DELETE SET NULL,
    decided_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_issue_triage_project_status
    ON issue_triage_items(project_id, triage_status, updated_at DESC);

CREATE INDEX IF NOT EXISTS idx_issue_triage_snoozed
    ON issue_triage_items(snoozed_until)
    WHERE triage_status = 'snoozed';

-- 4. 扩展 issue_comments 支持结构化澄清提问卡片（body 同步保留 Markdown 降级副本）
ALTER TABLE issue_comments
    ADD COLUMN IF NOT EXISTS question_json JSONB,
    ADD COLUMN IF NOT EXISTS question_answer_json JSONB,
    ADD COLUMN IF NOT EXISTS question_answered_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS question_answered_by UUID REFERENCES users(id) ON DELETE SET NULL;
