#![deny(warnings)]
//! `flow-api` —— 控制面 HTTP + SSE 服务（严格隔离，不依赖任何执行面 crate）。

pub mod auth;
pub mod auth_policy;
pub mod authz;
pub mod error;
pub mod outbound_http;
pub mod router_ext;
pub mod router_roadmap;
pub mod routes;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::routing::{delete, get, post, put};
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
        .route("/harnesses/probe", post(routes::catalog::probe_harness))
        .route(
            "/roles",
            get(routes::catalog::list_roles).post(routes::catalog::upsert_role),
        )
        .route("/roles/{id}", delete(routes::assets_extra::delete_role))
        .route(
            "/roles/{id}/revisions",
            get(routes::assets_extra::list_role_revisions),
        )
        .route(
            "/roles/{id}/revisions/{rev}/restore",
            post(routes::assets_extra::restore_role_revision),
        )
        .route(
            "/rules",
            get(routes::assets_extra::list_rules).post(routes::assets_extra::upsert_rule),
        )
        .route("/rules/{id}", delete(routes::assets_extra::delete_rule))
        .route(
            "/skills",
            get(routes::catalog::list_skills).post(routes::catalog::upsert_skill),
        )
        .route("/skills/{id}", delete(routes::assets_extra::delete_skill))
        .route(
            "/mcp-servers",
            get(routes::catalog::list_mcps).post(routes::catalog::upsert_mcp),
        )
        .route(
            "/mcp-servers/import",
            post(routes::assets_extra::import_mcps),
        )
        .route(
            "/mcp-servers/{id}",
            delete(routes::assets_extra::delete_mcp),
        )
        .route(
            "/mcp-servers/{id}/probe",
            post(routes::assets_extra::probe_mcp),
        )
        .route(
            "/workflows",
            get(routes::workflows::list_workflows).post(routes::workflows::save_workflow),
        )
        .route(
            "/workflows/validate",
            post(routes::workflows::validate_workflow),
        )
        .route(
            "/workflows/preflight",
            post(routes::assets_extra::preflight_inline),
        )
        .route(
            "/workflows/{id}",
            get(routes::workflows::get_workflow).delete(routes::assets_extra::delete_workflow),
        )
        .route(
            "/workflows/{id}/publish",
            post(routes::assets_extra::publish_workflow),
        )
        .route(
            "/workflows/{id}/revisions/{rev}/restore",
            post(routes::assets_extra::restore_workflow_revision),
        )
        .route(
            "/workflows/{id}/preflight",
            post(routes::assets_extra::preflight_workflow_by_id),
        )
        .route(
            "/workflows/{id}/endpoint",
            put(routes::workflows::set_workflow_endpoint),
        )
        // 工作流命名运行端点（Deploy as API）：外部系统按名触发已发布工作流
        .route(
            "/run/{endpoint_name}",
            post(routes::run_endpoint::run_by_endpoint),
        )
        .route(
            "/workflows/{id}/clone",
            post(routes::workflows::clone_workflow),
        )
        .route("/workflows/{id}/runs", post(routes::runs::trigger_run))
        // Git 代码仓库与需求工作项
        .route(
            "/projects/{id}/repositories",
            get(routes::repositories::list_repositories)
                .post(routes::repositories::upsert_repository),
        )
        .route(
            "/repositories/{id}",
            get(routes::repositories::get_repository)
                .delete(routes::repositories::delete_repository),
        )
        .route(
            "/repositories/{id}/verify",
            post(routes::repositories::verify_repository),
        )
        .route(
            "/projects/{id}/issues",
            get(routes::issues::list_issues).post(routes::issues::create_issue),
        )
        .route(
            "/issues/{id}",
            get(routes::issues::get_issue)
                .put(routes::issues::update_issue)
                .delete(routes::issues::delete_issue),
        )
        .route("/issues/{id}/comments", post(routes::issues::add_comment))
        .route(
            "/issues/{id}/dispatch",
            post(routes::issues::dispatch_issue),
        )
        // 运行时追踪与控制
        .route("/runs", get(routes::runs::list_runs))
        .route(
            "/runs/{id}",
            get(routes::runs::get_run_detail).delete(routes::run_control::delete_run),
        )
        .route("/runs/{id}/wait", get(routes::run_control::wait_run))
        .route("/runs/{id}/pause", post(routes::runs::pause_run))
        .route("/runs/{id}/resume", post(routes::runs::resume_run))
        .route("/runs/{id}/cancel", post(routes::runs::cancel_run))
        .route("/runs/{id}/rerun", post(routes::runs::rerun_run))
        .route(
            "/runs/{id}/rerun-from",
            post(routes::run_control::rerun_from_node),
        )
        .route("/runs/{id}/pass", post(routes::run_control::pass_run_node))
        .route(
            "/runs/{id}/retry",
            post(routes::run_control::retry_run_node),
        )
        .route("/runs/{id}/approve", post(routes::run_control::approve_run))
        .route("/runs/{id}/reject", post(routes::run_control::reject_run))
        .route(
            "/runs/{id}/events",
            get(routes::runs::stream_or_list_run_events),
        )
        .route(
            "/runs/{id}/events/ws",
            get(routes::run_events_ws::stream_run_events_ws),
        )
        .route(
            "/runs/{id}/logs.txt",
            get(routes::run_control::download_run_logs_txt),
        )
        .route(
            "/runs/{id}/workspace/tree",
            get(routes::workspace::run_ws_tree),
        )
        .route(
            "/runs/{id}/workspace/file",
            get(routes::workspace::run_ws_read_file).put(routes::workspace::run_ws_write_file),
        )
        .route(
            "/runs/{id}/workspace/search",
            get(routes::workspace::run_ws_search),
        )
        .route(
            "/runs/{id}/workspace/diff",
            get(routes::workspace::run_ws_diff),
        )
        .route(
            "/runs/{id}/workspace/log",
            get(routes::workspace::run_ws_git_log),
        )
        .route(
            "/runs/{id}/workspace/exec",
            post(routes::workspace::run_ws_exec),
        )
        .route(
            "/artifacts/{id}/download",
            get(routes::run_control::download_artifact),
        )
        .route(
            "/artifacts/{id}/preview",
            get(routes::run_control::preview_artifact),
        )
        // 常驻沙盒与即用即销毁沙盒管理
        .route(
            "/sandboxes",
            get(routes::sandboxes::list_sandboxes)
                .post(routes::sandboxes::create_persistent_sandbox),
        )
        .route(
            "/sandboxes/{id}",
            get(routes::sandboxes::get_sandbox).delete(routes::sandboxes::delete_sandbox),
        )
        .route(
            "/sandboxes/{id}/start",
            post(routes::sandboxes::start_sandbox),
        )
        .route(
            "/sandboxes/{id}/stop",
            post(routes::sandboxes::stop_sandbox),
        )
        .route(
            "/sandboxes/{id}/reset",
            post(routes::sandboxes::reset_sandbox),
        )
        .route(
            "/sandboxes/{id}/workspace/tree",
            get(routes::workspace::sbx_ws_tree),
        )
        .route(
            "/sandboxes/{id}/workspace/file",
            get(routes::workspace::sbx_ws_read_file).put(routes::workspace::sbx_ws_write_file),
        )
        .route(
            "/sandboxes/{id}/workspace/diff",
            get(routes::workspace::sbx_ws_diff),
        )
        .route(
            "/sandboxes/{id}/workspace/exec",
            post(routes::workspace::sbx_ws_exec),
        )
        // 审批收件箱
        .route("/approvals", get(routes::approvals::list_approvals))
        .route("/approvals/{id}", get(routes::approvals::get_approval))
        .route(
            "/approvals/{id}/decide",
            post(routes::approvals::decide_approval),
        )
        // 运维触发、分析统计与 MCP 网关
        .route(
            "/projects/{id}/webhooks",
            get(routes::ops::list_webhooks).post(routes::ops::create_webhook),
        )
        .route(
            "/projects/{id}/webhooks/{wid}",
            delete(routes::ops::delete_webhook),
        )
        .route("/webhooks/{id}/trigger", post(routes::ops::trigger_webhook))
        .route(
            "/runs/{id}/callbacks/{node_id}",
            post(routes::callbacks::receive_signed_callback),
        )
        .route(
            "/runs/{id}/callbacks/{node_id}/token",
            post(routes::callbacks::issue_callback_signature),
        )
        .route(
            "/workflows/{id}/export-package",
            get(routes::workflow_packages::export_package),
        )
        .route(
            "/projects/{id}/workflows/import-package",
            post(routes::workflow_packages::import_package),
        )
        .route(
            "/projects/{id}/schedules",
            get(routes::ops::list_schedules).post(routes::ops::create_schedule),
        )
        .route(
            "/projects/{id}/schedules/{sid}",
            delete(routes::ops::delete_schedule),
        )
        .route(
            "/projects/{id}/schedules/{sid}/toggle",
            post(routes::ops::toggle_schedule),
        )
        .route(
            "/projects/{id}/schedules/{sid}/run",
            post(routes::ops::trigger_schedule_now),
        )
        .route("/analytics", get(routes::analytics::get_analytics))
        .route(
            "/workflow-metrics",
            get(routes::analytics::get_workflow_metrics),
        )
        .route(
            "/mcp",
            post(|| async { axum::response::Redirect::permanent("/mcp") }),
        )
        .route("/audit-logs", get(routes::ops::list_audit_logs))
        .route("/system/openapi.json", get(routes::ops::openapi_spec));
    let api = router_ext::mount_extended_routes(api);

    let allowed_origins = auth_policy::parse_allowed_cors_origins();
    let cors_methods = [
        axum::http::Method::GET,
        axum::http::Method::POST,
        axum::http::Method::PUT,
        axum::http::Method::PATCH,
        axum::http::Method::DELETE,
        axum::http::Method::OPTIONS,
    ];
    let cors_headers = [
        axum::http::header::AUTHORIZATION,
        axum::http::header::CONTENT_TYPE,
        axum::http::header::ACCEPT,
    ];
    let explicit_origins: Vec<axum::http::HeaderValue> = allowed_origins
        .iter()
        .filter(|o| o.trim() != "*")
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = if explicit_origins.is_empty() {
        CorsLayer::new()
            .allow_methods(cors_methods)
            .allow_headers(cors_headers)
    } else {
        CorsLayer::new()
            .allow_origin(explicit_origins)
            .allow_credentials(true)
            .allow_methods(cors_methods)
            .allow_headers(cors_headers)
    };

    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/livez", get(routes::observability::livez))
        .route("/readyz", get(routes::observability::readyz))
        .route("/metrics", get(routes::observability::metrics))
        .route(
            "/mcp",
            post(routes::mcp_gateway::handle_mcp_rpc).with_state(state.clone()),
        )
        .nest("/api/v1", api)
        .with_state(state.clone())
        .layer(axum::middleware::from_fn(auth_policy::peer_ip_middleware))
        .layer(axum::middleware::from_fn(
            routes::observability::metrics_middleware,
        ))
        .layer(cors);

    if let Some(dir) = &state.config.static_dir {
        let index = dir.join("index.html");
        router =
            router.fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)));
    }

    router
}

/// 启动控制面 HTTP 服务器（支持协作优雅停机）。
pub async fn serve_with_shutdown<F>(
    cfg: ApiConfig,
    shutdown: F,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let storage = PgStorage::connect(&StorageConfig {
        database_url: cfg.database_url.clone(),
        artifact_root_dir: cfg.artifact_root_dir.clone(),
    })
    .await?;
    let key_ver = std::env::var("ZHUYE_FLOW_MASTER_KEY_VERSION")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .map_or(1, |v| v.max(1));
    let vault = CredentialVault::from_passphrase_or_hex(&cfg.master_key, key_ver)?;
    let listener = tokio::net::TcpListener::bind(cfg.listen_addr).await?;
    let addr = listener.local_addr()?;
    tracing::info!("flow-api 控制面已监听于 http://{addr}");
    let app = build_router(AppState {
        storage,
        vault,
        config: cfg,
    });
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await?;
    Ok(())
}

/// 启动控制面 HTTP 服务器。
pub async fn serve(cfg: ApiConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    serve_with_shutdown(cfg, std::future::pending::<()>()).await
}
