//! 并发限流配额、持久化执行定时器、项目级 KV 与内置 PG 知识检索仓储（零外部 DB）。

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcurrencyLimitRow {
    pub id: Uuid,
    pub scope_kind: String,
    pub scope_key: String,
    pub max_concurrency: i32,
    pub queue_limit: i32,
    pub overflow_policy: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionTimerRow {
    pub id: Uuid,
    pub run_id: Uuid,
    pub node_id: Option<String>,
    pub timer_kind: String,
    pub fire_at: DateTime<Utc>,
    pub status: String,
    pub config_ref: Option<String>,
    pub payload_json: Value,
    pub created_at: DateTime<Utc>,
    pub fired_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalKnowledgeHit {
    pub source_kind: String,
    pub source_id: Uuid,
    pub title: String,
    pub snippet: String,
    pub score: f64,
}

#[derive(Clone)]
pub struct ConcurrencyTimersRepo {
    pool: Pool,
}

impl ConcurrencyTimersRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn upsert_limit(
        &self,
        scope_kind: &str,
        scope_key: &str,
        max_concurrency: i32,
        queue_limit: i32,
        overflow_policy: &str,
    ) -> Result<ConcurrencyLimitRow, StorageError> {
        if !matches!(scope_kind, "workflow" | "project" | "pool") {
            return Err(StorageError::InvalidInput("非法 scope_kind".to_string()));
        }
        if !matches!(overflow_policy, "queue" | "cancel" | "fail") {
            return Err(StorageError::InvalidInput(
                "非法 overflow_policy".to_string(),
            ));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let max_c = max_concurrency.max(1);
        let q_lim = queue_limit.max(0);
        let row = client
            .query_one(
                r#"
                INSERT INTO concurrency_limits (
                    id, scope_kind, scope_key, max_concurrency, queue_limit, overflow_policy, updated_at
                ) VALUES ($1,$2,$3,$4,$5,$6,NOW())
                ON CONFLICT (scope_kind, scope_key) DO UPDATE SET
                    max_concurrency = EXCLUDED.max_concurrency,
                    queue_limit = EXCLUDED.queue_limit,
                    overflow_policy = EXCLUDED.overflow_policy,
                    updated_at = NOW()
                RETURNING id, scope_kind, scope_key, max_concurrency, queue_limit, overflow_policy, updated_at
                "#,
                &[&id, &scope_kind, &scope_key, &max_c, &q_lim, &overflow_policy],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(ConcurrencyLimitRow {
            id: row.get(0),
            scope_kind: row.get(1),
            scope_key: row.get(2),
            max_concurrency: row.get(3),
            queue_limit: row.get(4),
            overflow_policy: row.get(5),
            updated_at: row.get(6),
        })
    }

    pub async fn get_limit(
        &self,
        scope_kind: &str,
        scope_key: &str,
    ) -> Result<Option<ConcurrencyLimitRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                r#"
                SELECT id, scope_kind, scope_key, max_concurrency, queue_limit, overflow_policy, updated_at
                FROM concurrency_limits
                WHERE scope_kind = $1 AND scope_key = $2
                "#,
                &[&scope_kind, &scope_key],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| ConcurrencyLimitRow {
            id: r.get(0),
            scope_kind: r.get(1),
            scope_key: r.get(2),
            max_concurrency: r.get(3),
            queue_limit: r.get(4),
            overflow_policy: r.get(5),
            updated_at: r.get(6),
        }))
    }

    /// 登记一条持久化执行定时器（审批超时、SLA、长退避或 Wait 回调截止）。
    pub async fn schedule_timer(
        &self,
        run_id: Uuid,
        node_id: Option<&str>,
        timer_kind: &str,
        fire_at: DateTime<Utc>,
        config_ref: Option<&str>,
        payload_json: &Value,
    ) -> Result<ExecutionTimerRow, StorageError> {
        if !matches!(
            timer_kind,
            "approval_timeout" | "max_duration" | "retry_backoff" | "wait_callback"
        ) {
            return Err(StorageError::InvalidInput("非法 timer_kind".to_string()));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let row = client
            .query_one(
                r#"
                INSERT INTO execution_timers (
                    id, run_id, node_id, timer_kind, fire_at, status, config_ref, payload_json
                ) VALUES ($1,$2,$3,$4,$5,'pending',$6,$7)
                RETURNING id, run_id, node_id, timer_kind, fire_at, status, config_ref, payload_json, created_at, fired_at
                "#,
                &[&id, &run_id, &node_id, &timer_kind, &fire_at, &config_ref, payload_json],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(timer_from_row(row))
    }

    pub async fn list_due_timers(
        &self,
        limit: i64,
    ) -> Result<Vec<ExecutionTimerRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, run_id, node_id, timer_kind, fire_at, status, config_ref, payload_json, created_at, fired_at
                FROM execution_timers
                WHERE status = 'pending' AND fire_at <= NOW()
                ORDER BY fire_at ASC
                LIMIT $1
                "#,
                &[&limit.clamp(1, 200)],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows.into_iter().map(timer_from_row).collect())
    }

    pub async fn mark_timer_status(
        &self,
        timer_id: Uuid,
        status: &str,
    ) -> Result<bool, StorageError> {
        if !matches!(status, "fired" | "cancelled" | "skipped") {
            return Err(StorageError::InvalidInput("非法定时器终态".to_string()));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                UPDATE execution_timers
                SET status = $2, fired_at = CASE WHEN $2 = 'fired' THEN NOW() ELSE fired_at END
                WHERE id = $1 AND status = 'pending'
                "#,
                &[&timer_id, &status],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn kv_put(
        &self,
        project_id: Uuid,
        namespace: &str,
        key: &str,
        value_json: &Value,
        updated_by: Option<Uuid>,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        client
            .execute(
                r#"
                INSERT INTO kv_store (project_id, namespace, key, value_json, updated_by, updated_at)
                VALUES ($1,$2,$3,$4,$5,NOW())
                ON CONFLICT (project_id, namespace, key) DO UPDATE SET
                    value_json = EXCLUDED.value_json,
                    updated_by = EXCLUDED.updated_by,
                    updated_at = NOW()
                "#,
                &[&project_id, &namespace, &key, value_json, &updated_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(())
    }

    pub async fn kv_get(
        &self,
        project_id: Uuid,
        namespace: &str,
        key: &str,
    ) -> Result<Option<Value>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let row = client
            .query_opt(
                "SELECT value_json FROM kv_store WHERE project_id = $1 AND namespace = $2 AND key = $3",
                &[&project_id, &namespace, &key],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(row.map(|r| r.get(0)))
    }

    /// 内置 PostgreSQL FTS + 模糊匹配知识检索（覆盖规则与工作流元数据，零外部 DB）。
    pub async fn search_local_knowledge(
        &self,
        project_id: Option<Uuid>,
        query: &str,
        limit: i64,
    ) -> Result<Vec<LocalKnowledgeHit>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let q = query.trim();
        let like = format!("%{q}%");
        let lim = limit.clamp(1, 50);
        let rows = client
            .query(
                r#"
                SELECT source_kind, source_id, title, snippet, score FROM (
                    SELECT 'rule'::TEXT AS source_kind, id AS source_id, name AS title,
                           LEFT(content, 240) AS snippet,
                           (ts_rank(to_tsvector('simple', COALESCE(name, '') || ' ' || COALESCE(content, '')), plainto_tsquery('simple', $2))
                            + CASE WHEN name ILIKE $3 OR content ILIKE $3 THEN 0.5 ELSE 0.0 END)::DOUBLE PRECISION AS score
                    FROM catalog_rules
                    WHERE ($1::UUID IS NULL OR project_id = $1)
                      AND (
                        to_tsvector('simple', COALESCE(name, '') || ' ' || COALESCE(content, '')) @@ plainto_tsquery('simple', $2)
                        OR name ILIKE $3 OR content ILIKE $3
                      )
                    UNION ALL
                    SELECT 'workflow'::TEXT AS source_kind, id AS source_id, name AS title,
                           LEFT(COALESCE(description, ''), 240) AS snippet,
                           (ts_rank(to_tsvector('simple', COALESCE(name, '') || ' ' || COALESCE(description, '') || ' ' || COALESCE(key, '')), plainto_tsquery('simple', $2))
                            + CASE WHEN name ILIKE $3 OR description ILIKE $3 OR key ILIKE $3 THEN 0.4 ELSE 0.0 END)::DOUBLE PRECISION AS score
                    FROM workflows
                    WHERE ($1::UUID IS NULL OR project_id = $1)
                      AND (
                        to_tsvector('simple', COALESCE(name, '') || ' ' || COALESCE(description, '') || ' ' || COALESCE(key, '')) @@ plainto_tsquery('simple', $2)
                        OR name ILIKE $3 OR description ILIKE $3 OR key ILIKE $3
                      )
                ) hits
                ORDER BY score DESC, title ASC
                LIMIT $4
                "#,
                &[&project_id, &q, &like, &lim],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| LocalKnowledgeHit {
                source_kind: r.get(0),
                source_id: r.get(1),
                title: r.get(2),
                snippet: r.get(3),
                score: r.get(4),
            })
            .collect())
    }
}

fn timer_from_row(r: tokio_postgres::Row) -> ExecutionTimerRow {
    ExecutionTimerRow {
        id: r.get(0),
        run_id: r.get(1),
        node_id: r.get(2),
        timer_kind: r.get(3),
        fire_at: r.get(4),
        status: r.get(5),
        config_ref: r.get(6),
        payload_json: r.get(7),
        created_at: r.get(8),
        fired_at: r.get(9),
    }
}
