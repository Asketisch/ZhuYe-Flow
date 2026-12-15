-- 011: 工作流命名运行端点（Deploy as API）
-- 已发布工作流可绑定全局唯一 endpoint_name，外部系统经
-- POST /api/v1/run/{endpoint_name} 以调用者身份直接触发，无需知晓内部工作流 ID。

ALTER TABLE workflows ADD COLUMN IF NOT EXISTS endpoint_name TEXT;

-- 非空唯一：同一实例内端点名不可重复；未绑定的行（NULL）不参与唯一约束。
CREATE UNIQUE INDEX IF NOT EXISTS uq_workflows_endpoint_name
    ON workflows(endpoint_name) WHERE endpoint_name IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_workflows_endpoint_lookup
    ON workflows(endpoint_name) WHERE endpoint_name IS NOT NULL;
