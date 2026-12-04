#![deny(warnings)]
//! `flow-api` —— 控制面 HTTP + SSE 服务（严格隔离，不依赖任何执行面 crate）。

pub mod auth;
pub mod error;
pub mod routes;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::routing::{delete, get, post};
use axum::{Json, Router};
use flow_domain::CredentialVault;
use flow_storage::{PgStorage, StorageConfig};
use serde_json::json;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

/// 控制面启动配置。
#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub listen_addr: SocketAddr,
    pub database_url: String,
    pub artifact_root_dir: PathBuf,
    pub static_dir: Option<PathBuf>,
    pub jwt_secret: String,
    pub master_key: String,
}

/// Axum 共享状态。
#[derive(Clone)]
pub struct AppState {
    pub storage: PgStorage,
    pub vault: CredentialVault,
    pub config: ApiConfig,
}

async fn healthz() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "service": "flow-api" }))
}

/// 根据已连接存储构建控制面路由（亦可用于端到端测试）。
pub fn build_router(state: AppState) -> Router {
    let api = Router::new()
        // 认证与会话
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route(
            "/auth/api-tokens",
            get(auth::list_api_tokens).post(auth::create_api_token),
        )
        .route("/auth/api-tokens/{id}", delete(auth::revoke_api_token))
        // 项目与成员
        .route(
            "/projects",
            get(routes::projects::list_projects).post(routes::projects::create_project),
        )
        .route("/projects/{id}", get(routes::projects::get_project))
        .route(
            "/projects/{id}/members",
            get(routes::projects::list_members).put(routes::projects::upsert_member),
        )
        .route(
            "/projects/{id}/members/{uid}",
            delete(routes::projects::remove_member),
        )
        .route("/users", get(routes::projects::list_platform_users))
        // 三级凭据
        .route(
            "/credentials",
            get(routes::credentials::list_credentials).post(routes::credentials::create_credential),
        )
        .route(
            "/credentials/{id}",
            delete(routes::credentials::delete_credential),
        )
        // 目录资产与工作流编排
        .route("/harnesses", get(routes::catalog::list_harnesses))
        .route(
            "/roles",
            get(routes::catalog::list_roles).post(routes::catalog::upsert_role),
        )
        .route(
            "/skills",
            get(routes::catalog::list_skills).post(routes::catalog::upsert_skill),
        )
        .route(
            "/mcp-servers",
            get(routes::catalog::list_mcps).post(routes::catalog::upsert_mcp),
        )
        .route(
            "/workflows",
            get(routes::catalog::list_workflows).post(routes::catalog::save_workflow),
        )
        .route(
            "/workflows/validate",
            post(routes::catalog::validate_workflow),
        )
        .route("/workflows/{id}", get(routes::catalog::get_workflow))
        .route(
            "/workflows/{id}/clone",
            post(routes::catalog::clone_workflow),
        )
        .route("/workflows/{id}/runs", post(routes::runs::trigger_run))
        // 运行时追踪与控制
        .route("/runs", get(routes::runs::list_runs))
        .route("/runs/{id}", get(routes::runs::get_run_detail))
        .route("/runs/{id}/pause", post(routes::runs::pause_run))
        .route("/runs/{id}/resume", post(routes::runs::resume_run))
        .route("/runs/{id}/cancel", post(routes::runs::cancel_run))
        .route("/runs/{id}/rerun", post(routes::runs::rerun_run))
        .route(
            "/runs/{id}/events",
            get(routes::runs::stream_or_list_run_events),
        )
        .route(
            "/artifacts/{id}/download",
            get(routes::runs::download_artifact),
        )
        // 审批收件箱
        .route("/approvals", get(routes::approvals::list_approvals))
        .route("/approvals/{id}", get(routes::approvals::get_approval))
        .route(
            "/approvals/{id}/decide",
            post(routes::approvals::decide_approval),
        )
        // 运维触发与审计
        .route(
            "/projects/{id}/webhooks",
            get(routes::ops::list_webhooks).post(routes::ops::create_webhook),
        )
        .route("/webhooks/{id}/trigger", post(routes::ops::trigger_webhook))
        .route(
            "/projects/{id}/schedules",
            get(routes::ops::list_schedules).post(routes::ops::create_schedule),
        )
        .route("/audit-logs", get(routes::ops::list_audit_logs))
        .route("/system/openapi.json", get(routes::ops::openapi_spec));

    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .nest("/api/v1", api)
        .with_state(state.clone())
        .layer(CorsLayer::permissive());

    if let Some(dir) = &state.config.static_dir {
        let index = dir.join("index.html");
        router =
            router.fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)));
    }

    router
}

/// 启动控制面 HTTP 服务器。
pub async fn serve(cfg: ApiConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let storage = PgStorage::connect(&StorageConfig {
        database_url: cfg.database_url.clone(),
        artifact_root_dir: cfg.artifact_root_dir.clone(),
    })
    .await?;
    let vault = CredentialVault::from_passphrase_or_hex(&cfg.master_key, 1)?;
    let listener = tokio::net::TcpListener::bind(cfg.listen_addr).await?;
    let addr = listener.local_addr()?;
    tracing::info!("flow-api 控制面已监听于 http://{addr}");
    let app = build_router(AppState {
        storage,
        vault,
        config: cfg,
    });
    axum::serve(listener, app).await?;
    Ok(())
}
