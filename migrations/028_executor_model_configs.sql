-- 028: 全 Agent 模型端点配置（三级作用域 + AES-256-GCM 密文 API Key + 模型清单缓存）

CREATE TABLE IF NOT EXISTS executor_model_configs (
    id UUID PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('user_personal', 'project_shared', 'platform_shared')),
    owner_user_id UUID REFERENCES users(id) ON DELETE CASCADE,
    project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    executor_id TEXT NOT NULL,
    api_protocol TEXT NOT NULL DEFAULT 'openai_compat'
        CHECK (api_protocol IN ('openai_compat', 'anthropic', 'google', 'ollama')),
    base_url TEXT NOT NULL DEFAULT '',
    encrypted_api_key BYTEA NULL,
    key_version INTEGER NOT NULL DEFAULT 1,
    api_key_preview TEXT NOT NULL DEFAULT '',
    default_model TEXT NOT NULL DEFAULT '',
    models_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    models_fetched_at TIMESTAMPTZ NULL,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (scope = 'user_personal' AND owner_user_id IS NOT NULL AND project_id IS NULL) OR
        (scope = 'project_shared' AND project_id IS NOT NULL AND owner_user_id IS NULL) OR
        (scope = 'platform_shared' AND owner_user_id IS NULL AND project_id IS NULL)
    )
);

CREATE UNIQUE INDEX IF NOT EXISTS uidx_exec_cfg_personal
    ON executor_model_configs(owner_user_id, executor_id) WHERE scope = 'user_personal';
CREATE UNIQUE INDEX IF NOT EXISTS uidx_exec_cfg_project
    ON executor_model_configs(project_id, executor_id) WHERE scope = 'project_shared';
CREATE UNIQUE INDEX IF NOT EXISTS uidx_exec_cfg_platform
    ON executor_model_configs(executor_id) WHERE scope = 'platform_shared';
