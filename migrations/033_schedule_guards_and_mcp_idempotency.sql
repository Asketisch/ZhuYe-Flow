-- 定时任务守卫（零 Token 前置检测脚本、临时截止时间、错误分级熔断）与 MCP 幂等回执表。

ALTER TABLE schedules
    ADD COLUMN IF NOT EXISTS check_script TEXT,
    ADD COLUMN IF NOT EXISTS ends_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS ended_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS end_reason TEXT CHECK (end_reason IS NULL OR end_reason IN ('done', 'cutoff')),
    ADD COLUMN IF NOT EXISTS failure_streak INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS last_failure_kind TEXT CHECK (
        last_failure_kind IS NULL OR last_failure_kind IN (
            'auth_or_quota',
            'agent_reported',
            'transient',
            'other'
        )
    ),
    ADD COLUMN IF NOT EXISTS backoff_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS paused_reason TEXT;

-- 扩展执行状态以区分前置脚本跳过（零 LLM 调用）。
ALTER TABLE schedule_job_executions
    DROP CONSTRAINT IF EXISTS schedule_job_executions_status_check;
ALTER TABLE schedule_job_executions
    ADD CONSTRAINT schedule_job_executions_status_check
    CHECK (status IN ('running', 'succeeded', 'skipped', 'failed', 'timed_out'));

-- 索引到期且未结束的定时任务，便于 Worker 周期扫表。
CREATE INDEX IF NOT EXISTS idx_schedules_active_ends_at
    ON schedules (ends_at)
    WHERE ended_at IS NULL AND ends_at IS NOT NULL;

-- MCP 网关写操作幂等回执（按认证主体与 request_id 唯一，跨令牌完全隔离）。
CREATE TABLE IF NOT EXISTS mcp_request_receipts (
    actor_scope_key TEXT NOT NULL,
    request_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    request_fingerprint TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'completed', 'failed', 'outcome_unknown')),
    response_json JSONB,
    error_message TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (actor_scope_key, request_id)
);

CREATE INDEX IF NOT EXISTS idx_mcp_request_receipts_created
    ON mcp_request_receipts (created_at DESC);

-- MCP 网关滑动窗口调用审计（用于每小时限流与最近 200 条观测）。
CREATE TABLE IF NOT EXISTS mcp_gateway_events (
    id UUID PRIMARY KEY,
    actor_scope_key TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    is_write BOOLEAN NOT NULL DEFAULT FALSE,
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'replayed', 'error', 'rate_limited', 'denied')),
    request_id TEXT,
    detail TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_mcp_gateway_events_rate
    ON mcp_gateway_events (actor_scope_key, is_write, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_mcp_gateway_events_recent
    ON mcp_gateway_events (created_at DESC);
