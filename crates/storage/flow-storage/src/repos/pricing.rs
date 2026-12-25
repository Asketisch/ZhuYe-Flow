//! 模型费率卡仓储与成本核算用量聚合。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use flow_domain::{ModelPricing, UsageSlice};
use serde_json::json;
use uuid::Uuid;

use crate::StorageError;

/// 费率卡与成本核算用量仓储。
#[derive(Clone)]
pub struct PricingRepo {
    pool: Pool,
}

impl PricingRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    /// 列出全部费率卡条目（按 provider、model、生效时点排序）。
    pub async fn list_pricing(&self) -> Result<Vec<ModelPricing>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, provider, model, input_per_m_usd, output_per_m_usd,
                       cache_read_per_m_usd, cache_write_per_m_usd,
                       currency, source, note, effective_from
                FROM model_pricing
                ORDER BY provider ASC, model ASC, effective_from DESC
                "#,
                &[],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.iter().map(map_pricing_row).collect())
    }

    /// 新增一条费率（不覆盖同键历史：费率随生效时点演进，版本共存）。
    pub async fn create_pricing(
        &self,
        entry: &ModelPricing,
        actor: Option<Uuid>,
    ) -> Result<ModelPricing, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let effective_from = chrono::DateTime::parse_from_rfc3339(&entry.effective_from)
            .map_err(|e| StorageError::InvalidInput(format!("生效时点格式无效: {e}")))?
            .with_timezone(&Utc);
        let new_id = Uuid::new_v4();
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = tx
            .query_one(
                r#"
                INSERT INTO model_pricing (
                    id, provider, model, input_per_m_usd, output_per_m_usd,
                    cache_read_per_m_usd, cache_write_per_m_usd,
                    currency, source, note, effective_from, created_by
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                RETURNING id, provider, model, input_per_m_usd, output_per_m_usd,
                          cache_read_per_m_usd, cache_write_per_m_usd,
                          currency, source, note, effective_from
                "#,
                &[
                    &new_id,
                    &entry.provider,
                    &entry.model,
                    &entry.input_per_m_usd,
                    &entry.output_per_m_usd,
                    &entry.cache_read_per_m_usd,
                    &entry.cache_write_per_m_usd,
                    &entry.currency,
                    &entry.source,
                    &entry.note,
                    &effective_from,
                    &actor,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let created = map_pricing_row(&row);
        Self::log_change_tx(&tx, new_id, "upsert", &serde_json::json!(&created), actor).await?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(created)
    }

    /// 事务内删除一条费率并保留删除前的审计快照。
    pub async fn delete_pricing(
        &self,
        id: Uuid,
        actor: Option<Uuid>,
    ) -> Result<bool, StorageError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let tx = client
            .transaction()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let existing = tx
            .query_opt(
                r#"
                SELECT id, provider, model, input_per_m_usd, output_per_m_usd,
                       cache_read_per_m_usd, cache_write_per_m_usd,
                       currency, source, note, effective_from
                FROM model_pricing WHERE id = $1 FOR UPDATE
                "#,
                &[&id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let Some(row) = existing else {
            return Ok(false);
        };
        let snapshot =
            serde_json::to_value(map_pricing_row(&row)).unwrap_or_else(|_| json!({ "id": id }));
        tx.execute("DELETE FROM model_pricing WHERE id = $1", &[&id])
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Self::log_change_tx(&tx, id, "delete", &snapshot, actor).await?;
        tx.commit()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(true)
    }

    /// 事务内记录费率变更审计（快照落库，供回溯核对）。
    async fn log_change_tx(
        tx: &tokio_postgres::Transaction<'_>,
        pricing_id: Uuid,
        action: &str,
        snapshot: &serde_json::Value,
        actor: Option<Uuid>,
    ) -> Result<(), StorageError> {
        tx.execute(
            "INSERT INTO pricing_change_log (id, pricing_id, action, snapshot_json, actor_user_id)
             VALUES ($1, $2, $3, $4, $5)",
            &[&Uuid::new_v4(), &pricing_id, &action, snapshot, &actor],
        )
        .await
        .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    /// 汇总近 N 天内按 `(provider, model)` 归组的 Token 用量：
    /// Run 侧取 `node_runs.usage`（Agent 节点已标注归属），会话侧取 `assistant_messages`。
    pub async fn usage_by_model(
        &self,
        project_id: Option<Uuid>,
        days: i32,
    ) -> Result<Vec<UsageSlice>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let lookback = days.clamp(1, 365);
        // Run 侧（node_runs.usage）与会话侧（assistant_messages.token_usage_json）
        // 的键名同源：均为 `flow_protocol::TokenUsage` 的 serde 字段；聚合键的
        // 单点解析见 `flow_domain::pricing::UsageSlice::from_json`。
        let rows = client
            .query(
                r#"
                SELECT provider, model,
                       SUM(input_tokens)::bigint AS input_tokens,
                       SUM(output_tokens)::bigint AS output_tokens,
                       SUM(cache_read_tokens)::bigint AS cache_read_tokens,
                       SUM(cache_write_tokens)::bigint AS cache_write_tokens,
                       SUM(reasoning_tokens)::bigint AS reasoning_tokens,
                       SUM(reported_cost_usd)::double precision AS reported_cost_usd,
                       SUM(entries)::bigint AS entries
                FROM (
                    SELECT
                        COALESCE(NULLIF(nr.usage->>'provider', ''), 'unknown') AS provider,
                        COALESCE(NULLIF(nr.usage->>'model', ''), 'unknown') AS model,
                        COALESCE((nr.usage->>'input_tokens')::bigint, 0) AS input_tokens,
                        COALESCE((nr.usage->>'output_tokens')::bigint, 0) AS output_tokens,
                        COALESCE((nr.usage->>'cache_read_tokens')::bigint, 0) AS cache_read_tokens,
                        COALESCE((nr.usage->>'cache_write_tokens')::bigint, 0) AS cache_write_tokens,
                        COALESCE((nr.usage->>'reasoning_tokens')::bigint, 0) AS reasoning_tokens,
                        COALESCE((nr.usage->>'cost_usd')::double precision, 0.0) AS reported_cost_usd,
                        1::bigint AS entries
                    FROM node_runs nr
                    JOIN runs r ON r.id = nr.run_id
                    WHERE nr.status IN ('succeeded', 'failed')
                      AND (nr.usage->>'input_tokens') IS NOT NULL
                      AND ($1::uuid IS NULL OR r.project_id = $1)
                      AND nr.created_at >= NOW() - make_interval(days => $2)
                    UNION ALL
                    SELECT
                        COALESCE(NULLIF(m.executor_id, ''), 'unknown'),
                        COALESCE(NULLIF(m.model, ''), 'unknown'),
                        COALESCE((m.token_usage_json->>'input_tokens')::bigint, 0),
                        COALESCE((m.token_usage_json->>'output_tokens')::bigint, 0),
                        COALESCE((m.token_usage_json->>'cache_read_tokens')::bigint, 0),
                        COALESCE((m.token_usage_json->>'cache_write_tokens')::bigint, 0),
                        COALESCE((m.token_usage_json->>'reasoning_tokens')::bigint, 0),
                        COALESCE((m.token_usage_json->>'cost_usd')::double precision, 0.0),
                        1::bigint
                    FROM assistant_messages m
                    JOIN assistant_sessions s ON s.id = m.session_id
                    WHERE m.role = 'assistant'
                      AND ($1::uuid IS NULL OR s.project_id = $1)
                      AND m.created_at >= NOW() - make_interval(days => $2)
                ) usage_items
                GROUP BY provider, model
                "#,
                &[&project_id, &lookback],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let slices: Vec<UsageSlice> = rows.iter().map(map_usage_row).collect();
        Ok(slices)
    }
}

/// 将费率行映射为领域结构（时点序列化为 RFC3339，便于字典序比较）。
fn map_pricing_row(r: &tokio_postgres::Row) -> ModelPricing {
    let effective: DateTime<Utc> = r.get("effective_from");
    ModelPricing {
        id: Some(r.get("id")),
        provider: r.get("provider"),
        model: r.get("model"),
        input_per_m_usd: r.get("input_per_m_usd"),
        output_per_m_usd: r.get("output_per_m_usd"),
        cache_read_per_m_usd: r.get("cache_read_per_m_usd"),
        cache_write_per_m_usd: r.get("cache_write_per_m_usd"),
        currency: r.get("currency"),
        source: r.get("source"),
        note: r.get("note"),
        effective_from: effective.to_rfc3339(),
    }
}

/// 将用量聚合行映射为领域用量切片。
fn map_usage_row(r: &tokio_postgres::Row) -> UsageSlice {
    UsageSlice {
        provider: r.get("provider"),
        model: r.get("model"),
        input_tokens: r.get::<_, i64>("input_tokens").max(0) as u64,
        output_tokens: r.get::<_, i64>("output_tokens").max(0) as u64,
        cache_read_tokens: r.get::<_, i64>("cache_read_tokens").max(0) as u64,
        cache_write_tokens: r.get::<_, i64>("cache_write_tokens").max(0) as u64,
        reasoning_tokens: r.get::<_, i64>("reasoning_tokens").max(0) as u64,
        reported_cost_usd: r.get("reported_cost_usd"),
        entries: r.get::<_, i64>("entries").max(0) as u64,
    }
}
