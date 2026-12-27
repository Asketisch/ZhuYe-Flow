#![deny(warnings)]
//! 静态产物预览托管、Run 工作区接管恢复、需求 AI 澄清与 MR 交付追踪接口。

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use flow_domain::RbacAction;
use flow_protocol::RunPreviewSummary;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct ClarifyIssueReq {
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub apply_to_description: bool,
}

#[derive(Deserialize)]
pub struct CreateMrReq {
    pub issue_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub mr_url: String,
    #[serde(default)]
    pub source_branch: String,
    #[serde(default = "default_main")]
    pub target_branch: String,
    #[serde(default)]
    pub title: String,
}

fn default_main() -> String {
    "main".to_string()
}

#[derive(Deserialize)]
pub struct SyncMrReq {
    pub status: Option<String>,
}

#[derive(Deserialize)]
pub struct MrsQuery {
    pub issue_id: Option<Uuid>,
}

pub async fn get_run_preview(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::routes::runs::load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject)
        .await?;
    let prev = state
        .storage
        .previews_mrs()
        .get_preview_by_run(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("当前 Run 尚未生成静态预览站点".to_string()))?;
    let dto = RunPreviewSummary {
        id: prev.id,
        run_id: prev.run_id,
        project_id: prev.project_id,
        node_id: prev.node_id,
        source_path: prev.source_path,
        index_file: prev.index_file,
        spa_fallback: prev.spa_fallback,
        file_count: prev.file_count,
        total_bytes: prev.total_bytes,
        status: prev.status,
        dev_proxy_url: prev.dev_proxy_url,
        preview_url: format!("/api/v1/runs/{}/preview/site/", run_id),
    };
    Ok(Json(json!(dto)))
}

pub async fn stop_run_preview(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::routes::runs::load_authorized_run(
        &state,
        &auth,
        run_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let ok = state
        .storage
        .previews_mrs()
        .set_preview_status(run_id, "stopped")
        .await?;
    if !ok {
        return Err(ApiError::NotFound("预览站点不存在".to_string()));
    }
    Ok(Json(json!({ "stopped": true })))
}

pub async fn serve_preview_index(
    state: State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    crate::routes::runs::load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject)
        .await?;
    serve_preview_file_inner(&state, run_id, "").await
}

pub async fn serve_preview_path(
    state: State<AppState>,
    auth: AuthUser,
    Path((run_id, rel_path)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    crate::routes::runs::load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject)
        .await?;
    serve_preview_file_inner(&state, run_id, &rel_path).await
}

async fn serve_preview_file_inner(
    state: &AppState,
    run_id: Uuid,
    raw_rel: &str,
) -> Result<Response, ApiError> {
    let prev = state
        .storage
        .previews_mrs()
        .get_preview_by_run(run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("预览站点不存在".to_string()))?;
    if prev.status == "stopped" {
        return Err(ApiError::NotFound("预览站点已停止".to_string()));
    }
    let clean = raw_rel.trim_start_matches('/');
    let rel = if clean.is_empty() {
        prev.index_file.clone()
    } else {
        clean.to_string()
    };
    if flow_storage::blob_store::safe_join_under_root(std::path::Path::new("."), &rel).is_err() {
        return Err(ApiError::BadRequest("非法路径".to_string()));
    }
    let uri = format!("{}/{}", prev.storage_prefix, rel);
    let (bytes, served_path) = match state.storage.blob_store().read_uri(&uri).await {
        Ok(b) => (b, rel.as_str()),
        Err(_) if prev.spa_fallback => {
            let fallback_uri = format!("{}/{}", prev.storage_prefix, prev.index_file);
            let b = state.storage.blob_store().read_uri(&fallback_uri).await?;
            (b, prev.index_file.as_str())
        }
        Err(_) => return Err(ApiError::NotFound("预览文件不存在".to_string())),
    };
    let mime = guess_mime(served_path);
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("Referrer-Policy", "no-referrer")
        // 同源站点预览严禁同时授予 allow-scripts 与 allow-same-origin，默认完全隔离脚本执行。
        .header(
            header::CONTENT_SECURITY_POLICY,
            "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:;",
        )
        .body(Body::from(bytes))
        .unwrap_or_else(|_| Response::new(Body::empty())))
}

fn guess_mime(path: &str) -> &'static str {
    let p = path.to_ascii_lowercase();
    if p.ends_with(".html") || p.ends_with(".htm") {
        "text/html; charset=utf-8"
    } else if p.ends_with(".js") || p.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if p.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if p.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if p.ends_with(".svg") {
        "image/svg+xml"
    } else if p.ends_with(".png") {
        "image/png"
    } else {
        "application/octet-stream"
    }
}

pub async fn takeover_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::routes::runs::load_authorized_run(
        &state,
        &auth,
        run_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    state
        .storage
        .runs()
        .set_takeover(
            run_id,
            Some(auth.user_id),
            flow_protocol::PauseMode::AfterCurrent,
        )
        .await?;
    Ok(Json(
        json!({ "run_id": run_id, "taken_over_by": auth.user_id, "paused": true }),
    ))
}

pub async fn release_run(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::routes::runs::load_authorized_run(
        &state,
        &auth,
        run_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    state
        .storage
        .runs()
        .set_takeover(run_id, None, flow_protocol::PauseMode::AfterCurrent)
        .await?;
    if let Err(err) = state.storage.event_bus().notify_run_queued().await {
        tracing::warn!(run_id = %run_id, error = %err, "释放接管后广播 run_queued 失败");
    }
    Ok(Json(json!({ "run_id": run_id, "released": true })))
}

pub async fn reopen_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let updated = state
        .storage
        .issues()
        .update(
            issue_id,
            None,
            None,
            Some("todo"),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await?;
    Ok(Json(json!(updated)))
}

pub async fn close_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let updated = state
        .storage
        .issues()
        .update(
            issue_id,
            None,
            None,
            Some("done"),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await?;
    Ok(Json(json!(updated)))
}

pub async fn clarify_issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(issue_id): Path<Uuid>,
    Json(req): Json<ClarifyIssueReq>,
) -> Result<Json<Value>, ApiError> {
    let issue = state
        .storage
        .issues()
        .get_by_id(issue_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("需求工作项不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        issue.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;

    let focus = if req.question.trim().is_empty() {
        "拆解工程边界、接口契约与验收门禁"
    } else {
        req.question.trim()
    };
    let clarification = format!(
        "### 需求工程澄清建议 ({})\n\n- **目标范围**：围绕「{}」明确输入契约与异常降级策略。\n- **验收标准**：需配套自动化单元测试、PostgreSQL 集成验证与静态门禁检查。\n- **安全边界**：严禁硬编码密钥或跨项目越权访问。",
        focus, issue.title
    );
    if req.apply_to_description {
        let next_desc = if issue.description.trim().is_empty() {
            clarification.clone()
        } else {
            format!("{}\n\n{}", issue.description.trim(), clarification)
        };
        let _ = state
            .storage
            .issues()
            .update(
                issue_id,
                None,
                Some(&next_desc),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .await;
    }
    let _ = state
        .storage
        .issues()
        .add_comment(issue_id, Some(auth.user_id), &clarification)
        .await;
    Ok(Json(
        json!({ "issue_id": issue_id, "clarification": clarification }),
    ))
}

pub async fn list_mrs(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Query(q): Query<MrsQuery>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state
        .storage
        .previews_mrs()
        .list_mr_deliveries(Some(project_id), q.issue_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_mr(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateMrReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let mr_url = req.mr_url.trim();
    if !(mr_url.starts_with("http://") || mr_url.starts_with("https://")) {
        return Err(ApiError::BadRequest(
            "mr_url 必须以 http:// 或 https:// 开头".to_string(),
        ));
    }
    if let Some(issue_id) = req.issue_id {
        crate::routes::ownership::ensure_issue_in_project(&state, project_id, issue_id).await?;
    }
    if let Some(run_id) = req.run_id {
        crate::routes::ownership::ensure_run_in_project(&state, project_id, run_id).await?;
    }
    if let Some(repo_id) = req.repository_id {
        crate::routes::ownership::ensure_repo_in_project(&state, project_id, repo_id).await?;
    }
    let row = state
        .storage
        .previews_mrs()
        .create_mr_delivery(
            project_id,
            req.issue_id,
            req.run_id,
            req.repository_id,
            mr_url,
            req.source_branch.trim(),
            req.target_branch.trim(),
            req.title.trim(),
            Some(auth.user_id),
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn sync_mr_status(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<SyncMrReq>,
) -> Result<Json<Value>, ApiError> {
    let mr = state
        .storage
        .previews_mrs()
        .get_mr_delivery(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("MR 交付记录不存在".to_string()))?;
    require_project_permission(
        &state,
        &auth,
        mr.project_id,
        RbacAction::TriggerAndOperateRun,
    )
    .await?;
    let status = req.status.as_deref().unwrap_or("merged");
    if !matches!(status, "open" | "merged" | "closed" | "conflict") {
        return Err(ApiError::BadRequest(
            "status 仅支持 open / merged / closed / conflict".to_string(),
        ));
    }
    let row = state
        .storage
        .previews_mrs()
        .update_mr_status(id, status)
        .await?
        .ok_or_else(|| ApiError::NotFound("MR 交付记录不存在".to_string()))?;
    Ok(Json(json!(row)))
}
