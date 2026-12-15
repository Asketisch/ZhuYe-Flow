-- 010: 模型费率卡与成本核算投影
-- 支撑 Run 与 AI 会话的 Token 成本投影：上报金额优先，否则按费率卡公价回退，
-- 未命中费率的用量仅计数不计价（口径见 flow-domain::pricing）。

CREATE TABLE IF NOT EXISTS model_pricing (
    id UUID PRIMARY KEY,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    input_per_m_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
    output_per_m_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
    cache_read_per_m_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
    cache_write_per_m_usd DOUBLE PRECISION NOT NULL DEFAULT 0,
    currency TEXT NOT NULL DEFAULT 'USD',
    source TEXT NOT NULL DEFAULT 'public' CHECK (source IN ('public', 'custom')),
    note TEXT NOT NULL DEFAULT '',
    effective_from TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 费率查找路径：(provider, model) 精确匹配优先，其次 (provider, '*') 通配兜底，
-- 均取 effective_from <= 决算时点的最新一条。
CREATE INDEX IF NOT EXISTS idx_model_pricing_lookup
    ON model_pricing(provider, model, effective_from DESC);

CREATE TABLE IF NOT EXISTS pricing_change_log (
    id UUID PRIMARY KEY,
    pricing_id UUID NOT NULL REFERENCES model_pricing(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('upsert', 'delete')),
    snapshot_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    actor_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
