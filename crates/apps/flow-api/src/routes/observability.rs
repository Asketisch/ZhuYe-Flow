#![deny(warnings)]
//! 健康检查（`/livez`、`/readyz`）与轻量 Prometheus 指标（`/metrics`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::AppState;

static HTTP_REQUESTS_TOTAL: AtomicU64 = AtomicU64::new(0);
static HTTP_ERRORS_5XX_TOTAL: AtomicU64 = AtomicU64::new(0);
static HTTP_LATENCY_MS_SUM: AtomicU64 = AtomicU64::new(0);

/// 记录一次 HTTP 请求计数、5xx 错误计数与累计耗时。
pub(crate) async fn metrics_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let started = Instant::now();
    let resp = next.run(req).await;
    HTTP_REQUESTS_TOTAL.fetch_add(1, Ordering::Relaxed);
    if resp.status().is_server_error() {
        HTTP_ERRORS_5XX_TOTAL.fetch_add(1, Ordering::Relaxed);
    }
    HTTP_LATENCY_MS_SUM.fetch_add(started.elapsed().as_millis() as u64, Ordering::Relaxed);
    resp
}

/// 进程存活探针（不依赖外部数据库）。
pub async fn livez() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "flow-api" }))
}

/// 就绪探针（真实执行 `SELECT 1` 探测 PostgreSQL 连接池可用性）。
pub async fn readyz(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let ok = match state.storage.pool().get().await {
        Ok(client) => client.query_one("SELECT 1", &[]).await.is_ok(),
        Err(_) => false,
    };
    if ok {
        (
            StatusCode::OK,
            Json(json!({ "status": "ready", "db": "ok", "service": "flow-api" })),
        )
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "not_ready", "db": "unreachable", "service": "flow-api" })),
        )
    }
}

/// 导出 Prometheus 文本格式基础指标。
pub async fn metrics(State(state): State<AppState>) -> Response {
    let mut queued: i64 = 0;
    let mut running: i64 = 0;
    let mut waiting: i64 = 0;
    let mut db_up: u8 = 0;
    if let Ok(client) = state.storage.pool().get().await
        && let Ok(rows) = client
            .query(
                "SELECT status, COUNT(*)::BIGINT FROM runs GROUP BY status",
                &[],
            )
            .await
    {
        db_up = 1;
        for row in rows {
            let st: String = row.get(0);
            let cnt: i64 = row.get(1);
            match st.as_str() {
                "queued" => queued += cnt,
                "running" => running += cnt,
                "waiting_input" | "waiting_approval" | "waiting_capability" | "waiting_subflow" => {
                    waiting += cnt
                }
                _ => {}
            }
        }
    }
    let body = format!(
        "# HELP zhuye_flow_http_requests_total Total HTTP requests handled by flow-api.\n\
         # TYPE zhuye_flow_http_requests_total counter\n\
         zhuye_flow_http_requests_total {}\n\
         # HELP zhuye_flow_http_errors_5xx_total Total HTTP 5xx responses.\n\
         # TYPE zhuye_flow_http_errors_5xx_total counter\n\
         zhuye_flow_http_errors_5xx_total {}\n\
         # HELP zhuye_flow_http_latency_ms_sum Cumulative HTTP request duration in milliseconds.\n\
         # TYPE zhuye_flow_http_latency_ms_sum counter\n\
         zhuye_flow_http_latency_ms_sum {}\n\
         # HELP zhuye_flow_db_up Whether PostgreSQL probe succeeded.\n\
         # TYPE zhuye_flow_db_up gauge\n\
         zhuye_flow_db_up {}\n\
         # HELP zhuye_flow_runs_queued Number of queued runs.\n\
         # TYPE zhuye_flow_runs_queued gauge\n\
         zhuye_flow_runs_queued {}\n\
         # HELP zhuye_flow_runs_running Number of running runs.\n\
         # TYPE zhuye_flow_runs_running gauge\n\
         zhuye_flow_runs_running {}\n\
         # HELP zhuye_flow_runs_waiting Number of waiting runs.\n\
         # TYPE zhuye_flow_runs_waiting gauge\n\
         zhuye_flow_runs_waiting {}\n",
        HTTP_REQUESTS_TOTAL.load(Ordering::Relaxed),
        HTTP_ERRORS_5XX_TOTAL.load(Ordering::Relaxed),
        HTTP_LATENCY_MS_SUM.load(Ordering::Relaxed),
        db_up,
        queued,
        running,
        waiting,
    );
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

/// 只读探测数据库 Schema 兼容性（若数据库高于当前二进制认知，返回 503 并提示 `safe_mode_required`）。
pub async fn schema_compat(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.storage.check_schema_compat().await {
        Ok(report) if report.safe_mode_required => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "upgrade_required",
                "safe_mode_required": true,
                "report": report,
            })),
        ),
        Ok(report) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "safe_mode_required": false,
                "report": report,
            })),
        ),
        Err(err) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "unavailable",
                "safe_mode_required": false,
                "error": err.to_string(),
            })),
        ),
    }
}

/// 挂载 Schema 兼容性探针路由到 `/api/v1`。
pub fn mount_schema_compat_route(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router.route("/system/schema-compat", axum::routing::get(schema_compat))
}
