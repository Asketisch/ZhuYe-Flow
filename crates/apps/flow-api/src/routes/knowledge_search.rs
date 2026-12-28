//! 知识库检索闭环实现（决策 #2：内置 PG FTS/模糊检索 + 可插拔 HTTP Provider，零外部 DB）。

use axum::Json;
use serde_json::{Value, json};
use std::time::Instant;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::knowledge_markets::KnowledgeSearchReq;
use flow_domain::RbacAction;

/// 执行内置 PG FTS 检索（覆盖项目/全局规则与工作流元数据），若指定支持 `search_url` 的 HTTP 连接器则追加远端结果。
pub async fn execute_knowledge_search(
    state: &AppState,
    auth: &AuthUser,
    req: &KnowledgeSearchReq,
) -> Result<Json<Value>, ApiError> {
    let q = req.query.trim();
    if q.is_empty() {
        return Err(ApiError::BadRequest("检索关键词不能为空".to_string()));
    }
    let effective_pid = req.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(state, auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(auth)?;
    }

    let started = Instant::now();
    let limit = req.limit.clamp(1, 50) as i64;
    let mut hits: Vec<Value> = Vec::new();
    let mut provider_used = "pg_local_fts".to_string();

    if let Some(cid) = req.connector_id {
        let conn = state
            .storage
            .knowledge()
            .get_connector(cid)
            .await?
            .ok_or_else(|| ApiError::NotFound("知识库连接器不存在".to_string()))?;
        if let Some(cpid) = conn.project_id {
            require_project_permission(state, auth, cpid, RbacAction::ReadProject).await?;
        }
        let search_url = conn
            .config_json
            .get("search_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"));
        if let Some(url) = search_url {
            provider_used = format!("http_provider:{}", conn.provider);
            let pinned = crate::outbound_http::validate_outbound_url_pinned(url)
                .await
                .map_err(ApiError::BadRequest)?;
            let client = crate::outbound_http::safe_http_client_for_url(5, url, &pinned)
                .map_err(ApiError::BadRequest)?;
            if let Ok(resp) = client
                .post(url)
                .json(&json!({ "query": q, "kb_id": conn.kb_id, "limit": limit }))
                .send()
                .await
                && resp.status().is_success()
                && let Ok(body) = resp.json::<Value>().await
                && let Some(arr) = body
                    .get("hits")
                    .or_else(|| body.get("items"))
                    .and_then(|v| v.as_array())
            {
                for item in arr.iter().take(limit as usize) {
                    hits.push(item.clone());
                }
            }
            let latency_ms = started.elapsed().as_millis() as i32;
            let _ = state
                .storage
                .knowledge()
                .record_usage(
                    conn.id,
                    conn.project_id,
                    Some(auth.user_id),
                    None,
                    "search_knowledge",
                    q,
                    hits.len() as i32,
                    latency_ms,
                    "ok",
                )
                .await;
            return Ok(Json(json!({
                "provider": provider_used,
                "query": q,
                "items": hits,
                "total": hits.len(),
            })));
        }
    }

    let local_hits = state
        .storage
        .concurrency_timers()
        .search_local_knowledge(effective_pid, q, limit)
        .await?;
    for h in local_hits {
        hits.push(json!({
            "source_kind": h.source_kind,
            "source_id": h.source_id,
            "title": h.title,
            "snippet": h.snippet,
            "score": h.score,
        }));
    }
    if let Some(cid) = req.connector_id {
        let latency_ms = started.elapsed().as_millis() as i32;
        let _ = state
            .storage
            .knowledge()
            .record_usage(
                cid,
                effective_pid,
                Some(auth.user_id),
                None,
                "search_knowledge",
                q,
                hits.len() as i32,
                latency_ms,
                "ok",
            )
            .await;
    }

    Ok(Json(json!({
        "provider": provider_used,
        "query": q,
        "items": hits,
        "total": hits.len(),
    })))
}
