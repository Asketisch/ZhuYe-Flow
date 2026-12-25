//! Run 运行日志导出、产物安全预览与产物下载接口。

use std::fmt::Write as _;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use flow_domain::RbacAction;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

#[derive(Deserialize)]
pub struct LogsExportQuery {
    pub node_id: Option<String>,
}

/// 从产物相对路径中提取安全的下载文件名，剥离路径分隔符与控制字符。
fn sanitize_download_filename(relative_path: &str, fallback_id: Uuid) -> String {
    let base = relative_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\' && *c != ';')
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        format!("artifact-{fallback_id}")
    } else {
        cleaned
    }
}

/// 导出格式化纯文本完整运行日志（`logs.txt`）。
pub async fn download_run_logs_txt(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
    Query(q): Query<LogsExportQuery>,
) -> Result<Response, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let events = state
        .storage
        .runs()
        .list_events_filtered(run_id, q.node_id.as_deref(), None, 0, 5000)
        .await?;

    let mut out = String::new();
    let _ = writeln!(out, "# ZhuYe-Flow Run {run_id} ({})", run.status);
    let _ = writeln!(out, "# Created: {}\n", run.created_at.to_rfc3339());
    for ev in events {
        let node = ev.node_id.as_deref().unwrap_or("-");
        let stream_tag = ev.stream.as_deref().unwrap_or("-");
        let trunc_tag = if ev.truncated { " [TRUNCATED]" } else { "" };
        let body = ev
            .payload
            .get("line")
            .or_else(|| ev.payload.get("text"))
            .or_else(|| ev.payload.get("delta"))
            .or_else(|| ev.payload.get("stdout"))
            .or_else(|| ev.payload.get("stderr"))
            .or_else(|| ev.payload.get("reason"))
            .and_then(|v| v.as_str())
            .map_or_else(
                || serde_json::to_string(&ev.payload).unwrap_or_default(),
                ToString::to_string,
            );
        let _ = writeln!(
            out,
            "[{}] [{}] [{}] [{}]{trunc_tag} {}: {}",
            ev.created_at.to_rfc3339(),
            ev.category,
            node,
            stream_tag,
            ev.event_type,
            body
        );
    }

    let mut resp = Response::new(Body::from(out.into_bytes()));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        "text/plain; charset=utf-8".parse().unwrap(),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"run-{run_id}-logs.txt\"")
            .parse()
            .unwrap(),
    );
    resp.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    Ok(resp)
}

/// 在线安全预览产物文件内容（强制独立沙箱源，彻底杜绝同源 XSS）。
pub async fn preview_artifact(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(artifact_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let row = state
        .storage
        .artifacts()
        .get_by_id(artifact_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("产物不存在".to_string()))?;
    load_authorized_run(&state, &auth, row.run_id, RbacAction::ReadProject).await?;
    let bytes = state
        .storage
        .blob_store()
        .read_uri(&row.storage_uri)
        .await?;

    let content_type = if row.relative_path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if row.relative_path.ends_with(".svg") {
        "image/svg+xml; charset=utf-8"
    } else if row.relative_path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if row.media_type.contains("charset") {
        row.media_type.as_str()
    } else if row.media_type.starts_with("text/") {
        "text/plain; charset=utf-8"
    } else {
        row.media_type.as_str()
    };

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = content_type.parse() {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    resp.headers_mut()
        .insert(header::CONTENT_DISPOSITION, "inline".parse().unwrap());
    resp.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    // 修复原因：去除 allow-same-origin，避免内联 HTML/SVG 产物与控制面共享 Origin 窃取凭据。
    resp.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:;"
            .parse()
            .unwrap(),
    );
    Ok(resp)
}

/// 下载运行产物原始字节流（强制附件下载 + 禁 MIME 嗅探 + 沙箱 CSP，防直接打开触发 XSS）。
pub async fn download_artifact(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(artifact_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let row = state
        .storage
        .artifacts()
        .get_by_id(artifact_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("产物不存在".to_string()))?;
    load_authorized_run(&state, &auth, row.run_id, RbacAction::ReadProject).await?;
    let bytes = state
        .storage
        .blob_store()
        .read_uri(&row.storage_uri)
        .await?;

    let filename = sanitize_download_filename(&row.relative_path, row.id);
    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = row.media_type.parse() {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd) = format!("attachment; filename=\"{filename}\"").parse() {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    resp.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    resp.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        "sandbox; default-src 'none'".parse().unwrap(),
    );
    Ok(resp)
}
