-- 031: ToolHub 运行指标流水与多子代理评议/工具自迭代留痕字段

CREATE TABLE IF NOT EXISTS toolhub_invocations (
    id            UUID PRIMARY KEY,
    project_id    UUID REFERENCES projects(id) ON DELETE CASCADE,
    tool_id       UUID REFERENCES toolhub_tools(id) ON DELETE SET NULL,
    tool_key      TEXT NOT NULL,
    tool_version  TEXT NOT NULL,
    run_id        UUID REFERENCES runs(id) ON DELETE SET NULL,
    node_id       TEXT,
    ok            BOOLEAN NOT NULL,
    duration_ms   INTEGER NOT NULL DEFAULT 0,
    error_summary TEXT,
    invoked_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_toolhub_invocations_tool_time
    ON toolhub_invocations (tool_id, invoked_at DESC);

CREATE INDEX IF NOT EXISTS idx_toolhub_invocations_key_time
    ON toolhub_invocations (tool_key, invoked_at DESC);

ALTER TABLE capability_requests
    ADD COLUMN IF NOT EXISTS action TEXT NOT NULL DEFAULT 'create',
    ADD COLUMN IF NOT EXISTS target_tool_key TEXT,
    ADD COLUMN IF NOT EXISTS target_tool_version TEXT,
    ADD COLUMN IF NOT EXISTS failure_evidence TEXT,
    ADD COLUMN IF NOT EXISTS council_verdict JSONB;
