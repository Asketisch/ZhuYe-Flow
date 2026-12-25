#![deny(warnings)]
//! 控制面管理 Agent 观测接口：查询介入决策记录、节点双态汇报缓存与下载 JSONL 日志。
//!
//! 严格遵循控制面/执行面解耦红线：仅通过 `PgStorage` 与 `ArtifactBlobStore` 只读访问。

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use flow_domain::{MANAGER_CACHE_BLOB_REL_PATH, RbacAction};
use flow_protocol::{NodeReportEntry, WorkflowSnapshot};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

fn resolve_cache_uri(run_id: Uuid, variables: &Value) -> String {
    let expected_prefix = format!("local://{run_id}/");
    variables
        .get("_manager_report_cache_uri")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with(&expected_prefix) && !s.contains(".."))
        .map_or_else(
            || format!("{expected_prefix}{MANAGER_CACHE_BLOB_REL_PATH}"),
            ToString::to_string,
        )
}

/// 获取指定 Run 的管理 Agent 配置快照、全部介入决策记录与节点汇报缓存条目。
pub async fn get_run_manager_overview(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let snap: Option<WorkflowSnapshot> = serde_json::from_value(run.workflow_snapshot.clone()).ok();
    let manager_spec = snap.and_then(|s| s.workflow.manager);

    let interventions = state
        .storage
        .manager_interventions()
        .list_by_run(run_id)
        .await?;

    let cache_uri = resolve_cache_uri(run_id, &run.variables);
    let mut reports: Vec<NodeReportEntry> = Vec::new();
    let mut has_cache_file = false;
    if let Ok(bytes) = state.storage.blob_store().read_uri(&cache_uri).await {
        has_cache_file = true;
        if let Ok(text) = String::from_utf8(bytes) {
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(entry) = serde_json::from_str::<NodeReportEntry>(trimmed) {
                    reports.push(entry);
                }
            }
        }
    }

    let ok_count = reports.iter().filter(|r| r.status.as_str() == "ok").count();
    let failed_count = reports
        .iter()
        .filter(|r| r.status.as_str() == "failed")
        .count();

    Ok(Json(json!({
        "run_id": run_id,
        "manager_spec": manager_spec,
        "has_cache_file": has_cache_file,
        "report_cache_uri": has_cache_file.then_some(cache_uri),
        "summary": {
            "total_reports": reports.len(),
            "ok_reports": ok_count,
            "failed_reports": failed_count,
            "total_interventions": interventions.len(),
            "failure_interventions": interventions
                .iter()
                .filter(|i| i.trigger_kind == "node_failed" && i.status != "budget_exhausted")
                .count(),
            "final_summary": run.variables.get("_manager_summary"),
            "next_steps": run.variables.get("_manager_next_steps").cloned().unwrap_or_else(|| json!([])),
            "triggered_run_id": run.variables.get("_manager_next_run_id"),
        },
        "interventions": interventions,
        "reports": reports,
    })))
}

/// 下载指定 Run 的完整节点双态汇报日志缓存文件（`node_reports.jsonl`）。
pub async fn download_run_manager_report_cache(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let cache_uri = resolve_cache_uri(run_id, &run.variables);
    let bytes = state
        .storage
        .blob_store()
        .read_uri(&cache_uri)
        .await
        .unwrap_or_default();

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/x-ndjson; charset=utf-8".parse().unwrap(),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"run-{run_id}-node-reports.jsonl\"")
            .parse()
            .unwrap(),
    );
    Ok(resp)
}
