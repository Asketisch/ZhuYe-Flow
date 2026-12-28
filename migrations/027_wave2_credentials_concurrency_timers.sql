-- Wave 2/3 增量架构迁移（纯 PG17 底座，严禁引入外部数据库依赖）：
-- 1. 凭据最小权限绑定与自定义敏感输出字段脱敏列表；
-- 2. runs 记录 continue_as_new 血缘与存活耗时 elapsed_alive_ms；
-- 3. 三级并发配额表 concurrency_limits 与持久化定时器表 execution_timers；
-- 4. 项目级键值命名空间表 kv_store（_kv 语义）。

ALTER TABLE credentials
    ADD COLUMN IF NOT EXISTS allowed_node_kinds JSONB NOT NULL DEFAULT '[]'::jsonb,
    ADD COLUMN IF NOT EXISTS allowed_executors JSONB NOT NULL DEFAULT '[]'::jsonb,
    ADD COLUMN IF NOT EXISTS sensitive_output_fields JSONB NOT NULL DEFAULT '[]'::jsonb;

ALTER TABLE runs
    ADD COLUMN IF NOT EXISTS continued_from_run_id UUID NULL,
    ADD COLUMN IF NOT EXISTS elapsed_alive_ms BIGINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS concurrency_limits (
    id UUID PRIMARY KEY,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('workflow', 'project', 'pool')),
    scope_key TEXT NOT NULL,
    max_concurrency INT NOT NULL CHECK (max_concurrency >= 1),
    queue_limit INT NOT NULL DEFAULT 100 CHECK (queue_limit >= 0),
    overflow_policy TEXT NOT NULL DEFAULT 'queue' CHECK (overflow_policy IN ('queue', 'cancel', 'fail')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scope_kind, scope_key)
);

CREATE TABLE IF NOT EXISTS execution_timers (
    id UUID PRIMARY KEY,
    run_id UUID NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    node_id TEXT NULL,
    timer_kind TEXT NOT NULL CHECK (timer_kind IN ('approval_timeout', 'max_duration', 'retry_backoff', 'wait_callback')),
    fire_at TIMESTAMPTZ NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'fired', 'cancelled', 'skipped')),
    config_ref TEXT NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    fired_at TIMESTAMPTZ NULL
);

CREATE INDEX IF NOT EXISTS idx_execution_timers_due
    ON execution_timers (fire_at ASC)
    WHERE status = 'pending';

CREATE TABLE IF NOT EXISTS kv_store (
    project_id UUID NOT NULL,
    namespace TEXT NOT NULL DEFAULT 'default',
    key TEXT NOT NULL,
    value_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_by UUID NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (project_id, namespace, key)
);
