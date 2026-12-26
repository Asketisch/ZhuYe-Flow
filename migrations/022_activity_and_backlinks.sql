-- 022: 统一实体活动流、单层线程化评论降噪与自动双向反向引用

ALTER TABLE issue_comments
    ADD COLUMN IF NOT EXISTS parent_comment_id UUID REFERENCES issue_comments(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS entry_kind TEXT NOT NULL DEFAULT 'human_comment',
    ADD COLUMN IF NOT EXISTS visibility TEXT NOT NULL DEFAULT 'internal',
    ADD COLUMN IF NOT EXISTS linked_run_id UUID REFERENCES runs(id) ON DELETE SET NULL;

ALTER TABLE issue_comments DROP CONSTRAINT IF EXISTS issue_comments_entry_kind_check;
ALTER TABLE issue_comments ADD CONSTRAINT issue_comments_entry_kind_check CHECK (
    entry_kind IN ('human_comment', 'agent_summary', 'agent_trace', 'system_event')
);

ALTER TABLE issue_comments DROP CONSTRAINT IF EXISTS issue_comments_visibility_check;
ALTER TABLE issue_comments ADD CONSTRAINT issue_comments_visibility_check CHECK (
    visibility IN ('internal', 'external')
);

CREATE INDEX IF NOT EXISTS idx_issue_comments_thread
    ON issue_comments(issue_id, entry_kind, created_at ASC);

CREATE TABLE IF NOT EXISTS entity_activities (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    actor_type TEXT NOT NULL DEFAULT 'user',
    actor_id TEXT,
    verb TEXT NOT NULL,
    field_diffs_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    summary TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_entity_activities_lookup
    ON entity_activities(project_id, entity_type, entity_id, created_at DESC);

CREATE TABLE IF NOT EXISTS entity_references (
    id UUID PRIMARY KEY,
    project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    src_type TEXT NOT NULL,
    src_id TEXT NOT NULL,
    src_sub_id TEXT NOT NULL DEFAULT '',
    dst_type TEXT NOT NULL,
    dst_id TEXT NOT NULL,
    excerpt TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (project_id, src_type, src_id, src_sub_id, dst_type, dst_id)
);

CREATE INDEX IF NOT EXISTS idx_entity_references_dst
    ON entity_references(project_id, dst_type, dst_id);
