#![deny(warnings)]
//! 节点结束双态汇报缓存（`node_reports.jsonl`）。
//!
//! - 正常节点（`Succeeded` / `Skipped`）及已被静态 `OnFailure` 边兜底的失败节点仅追加写入本缓存，
//!   **不激活**管理 Agent，实现正常路径零额外 LLM 成本；
//! - 权威副本持久化在 `ArtifactBlobStore`（跨无状态 Worker 共享，不受 `RollbackGit` 影响），
//!   工作区 `.zhuye_flow_scratch/_manager/node_reports.jsonl` 维护只读镜像供原生工具深查。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use flow_domain::{
    MANAGER_CACHE_BLOB_REL_PATH, MANAGER_CACHE_LOCAL_REL_PATH, redact_json_value, redact_secrets,
    truncate_log_head_tail,
};
use flow_protocol::{
    FlowEventCategory, NodeKind, NodeReportEntry, NodeReportStatus, NodeRunStatus, NodeSpec,
};
use flow_storage::PgStorage;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::state::emit_flow_event;

/// Run 级节点汇报 JSONL 日志缓存器。
pub struct RunReportCache {
    run_id: Uuid,
    mirror_path: PathBuf,
    max_entry_log_chars: usize,
    entries: Vec<NodeReportEntry>,
    storage_uri: Option<String>,
}

impl RunReportCache {
    /// 启动或断点恢复时从权威存储水合历史缓存并重建本地只读镜像。
    pub async fn hydrate_or_new(
        storage: &PgStorage,
        run_id: Uuid,
        workspace_dir: &Path,
        existing_uri: Option<&str>,
        max_entry_log_chars: usize,
    ) -> Self {
        let mirror_path = workspace_dir.join(MANAGER_CACHE_LOCAL_REL_PATH);
        let uri_hint = existing_uri.map_or_else(
            || format!("local://{run_id}/{MANAGER_CACHE_BLOB_REL_PATH}"),
            ToString::to_string,
        );

        let mut entries = Vec::new();
        let mut storage_uri = None;

        if let Ok(bytes) = storage.blob_store().read_uri(&uri_hint).await {
            storage_uri = Some(uri_hint);
            if let Ok(text) = String::from_utf8(bytes) {
                for line in text.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(item) = serde_json::from_str::<NodeReportEntry>(trimmed) {
                        entries.push(item);
                    }
                }
            }
        }

        let cache = Self {
            run_id,
            mirror_path,
            max_entry_log_chars: max_entry_log_chars.max(200),
            entries,
            storage_uri,
        };
        if !cache.entries.is_empty() {
            cache.resync_workspace_mirror().await;
        }
        cache
    }

    /// 返回当前已缓存的全部节点汇报条目。
    pub fn entries(&self) -> &[NodeReportEntry] {
        &self.entries
    }

    /// 返回权威缓存存储 URI（若至少写入过一条汇报）。
    pub fn storage_uri(&self) -> Option<&str> {
        self.storage_uri.as_deref()
    }

    /// 在 `RollbackGit` 或恢复后确保工作区本地镜像文件完整存在。
    pub async fn resync_workspace_mirror(&self) {
        let body = self.serialize_jsonl();
        if let Some(parent) = self.mirror_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let tmp = self.mirror_path.with_extension("jsonl.tmp");
        if tokio::fs::write(&tmp, body.as_bytes()).await.is_ok() {
            let _ = tokio::fs::rename(&tmp, &self.mirror_path).await;
        }
    }

    /// 脱敏、截断并追加一条节点结束汇报（同步写入权威存储与本地镜像，并发布缓存事件）。
    pub async fn append_entry(
        &mut self,
        storage: &PgStorage,
        mut entry: NodeReportEntry,
    ) -> NodeReportEntry {
        entry.seq = self.entries.last().map_or(1, |e| e.seq + 1);
        entry.summary = redact_secrets(&entry.summary);
        entry.error = entry.error.map(|s| redact_secrets(&s));
        entry.log_excerpt = truncate_log_head_tail(
            &redact_secrets(&entry.log_excerpt),
            self.max_entry_log_chars,
        );
        for val in entry.outputs_digest.values_mut() {
            *val = compact_json_value(redact_json_value(val), 600);
        }

        self.entries.push(entry.clone());
        let jsonl = self.serialize_jsonl();

        if let Ok((uri, _sha)) = storage
            .blob_store()
            .put_bytes(self.run_id, MANAGER_CACHE_BLOB_REL_PATH, jsonl.as_bytes())
            .await
        {
            self.storage_uri = Some(uri);
        }
        self.resync_workspace_mirror().await;

        emit_flow_event(
            storage,
            self.run_id,
            Some(&entry.node_id),
            FlowEventCategory::Log,
            "manager.report_cached",
            json!({
                "seq": entry.seq,
                "attempt": entry.attempt,
                "status": entry.status.as_str(),
                "node_status": entry.node_status,
                "handled_by": entry.handled_by,
                "cache_uri": self.storage_uri,
            }),
        )
        .await;

        entry
    }

    fn serialize_jsonl(&self) -> String {
        let mut buf = String::new();
        for e in &self.entries {
            if let Ok(line) = serde_json::to_string(e) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        buf
    }
}

/// 构造节点结束汇报参数。
pub struct BuildReportParams<'a> {
    pub node: &'a NodeSpec,
    pub attempt: i32,
    pub rework_count: i32,
    pub node_status: NodeRunStatus,
    pub handled_by: Option<&'a str>,
    pub started_at: Option<DateTime<Utc>>,
    pub outputs: &'a BTreeMap<String, Value>,
    pub error: Option<&'a str>,
    pub fallback_summary: &'a str,
}

/// 从节点输出与运行事件构造结构化 [`NodeReportEntry`]。
pub async fn build_node_report(
    storage: &PgStorage,
    run_id: Uuid,
    params: BuildReportParams<'_>,
) -> NodeReportEntry {
    let status = if params.node_status == NodeRunStatus::Failed {
        NodeReportStatus::Failed
    } else {
        NodeReportStatus::Ok
    };

    let duration_ms = params
        .started_at
        .map_or(0, |s| (Utc::now() - s).num_milliseconds().max(0) as u64);

    let kind = match &params.node.kind {
        NodeKind::Task { executor } => format!("task:{executor}"),
        NodeKind::Agent { .. } => "agent".to_string(),
        NodeKind::Approval { .. } => "approval".to_string(),
        NodeKind::SubFlow { .. } => "sub_flow".to_string(),
        NodeKind::Discussion { .. } => "discussion".to_string(),
        NodeKind::Join => "join".to_string(),
    };

    let artifacts: Vec<String> = params
        .node
        .artifact_outputs
        .iter()
        .map(|a| a.name.clone())
        .collect();

    let mut log_parts = Vec::new();
    for key in [
        "stdout",
        "stderr",
        "final_output",
        "verification_log",
        "reason",
    ] {
        if let Some(s) = params
            .outputs
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            log_parts.push(format!("[{key}]\n{s}"));
        }
    }
    if let Some(err) = params.error.filter(|s| !s.trim().is_empty()) {
        log_parts.push(format!("[error]\n{err}"));
    }

    // 输出字段本身较稀疏时补充读取本节点近期日志/工具事件
    if log_parts.is_empty()
        && let Ok(events) = storage
            .runs()
            .list_events_tail(run_id, Some(&params.node.id), None, 120)
            .await
    {
        let lines: Vec<String> = events
            .into_iter()
            .filter(|ev| matches!(ev.category.as_str(), "log" | "tool" | "model"))
            .rev()
            .take(25)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|ev| {
                let text = ev
                    .payload
                    .get("line")
                    .or_else(|| ev.payload.get("stdout"))
                    .or_else(|| ev.payload.get("stderr"))
                    .or_else(|| ev.payload.get("text"))
                    .and_then(|v| v.as_str())
                    .map_or_else(|| ev.payload.to_string(), ToString::to_string);
                format!("{}: {}", ev.event_type, truncate_log_head_tail(&text, 240))
            })
            .collect();
        if !lines.is_empty() {
            log_parts.push(lines.join("\n"));
        }
    }

    let summary = params
        .error
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            params
                .outputs
                .get("reason")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            params
                .outputs
                .get("final_output")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(params.fallback_summary);

    NodeReportEntry {
        seq: 0,
        node_id: params.node.id.clone(),
        title: params.node.title.clone(),
        kind,
        attempt: params.attempt,
        rework_count: params.rework_count,
        status,
        node_status: params.node_status.as_str().to_string(),
        handled_by: params.handled_by.map(ToString::to_string),
        duration_ms,
        summary: truncate_log_head_tail(summary, 240),
        outputs_digest: params.outputs.clone(),
        artifacts,
        log_excerpt: log_parts.join("\n\n"),
        error: params.error.map(ToString::to_string),
        recorded_at: Utc::now(),
    }
}

fn compact_json_value(val: Value, max_str_chars: usize) -> Value {
    match val {
        Value::String(s) => Value::String(truncate_log_head_tail(&s, max_str_chars)),
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .take(20)
                .map(|v| compact_json_value(v, 240))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .take(24)
                .map(|(k, v)| (k, compact_json_value(v, 240)))
                .collect(),
        ),
        other => other,
    }
}

/// 若缓存器启用，记录节点跳过汇报（不激活管理 Agent）。
pub async fn record_skip_report_if_enabled(
    storage: &PgStorage,
    run_id: Uuid,
    node: &NodeSpec,
    attempt: i32,
    rework_count: i32,
    reason: &str,
    cache: Option<&mut RunReportCache>,
) {
    let Some(cache) = cache else {
        return;
    };
    let outs = BTreeMap::from([("reason".to_string(), json!(reason))]);
    let entry = build_node_report(
        storage,
        run_id,
        BuildReportParams {
            node,
            attempt: attempt.max(1),
            rework_count,
            node_status: NodeRunStatus::Skipped,
            handled_by: None,
            started_at: None,
            outputs: &outs,
            error: None,
            fallback_summary: reason,
        },
    )
    .await;
    cache.append_entry(storage, entry).await;
}

/// 若缓存器启用，构造并追加单条节点结束汇报并返回其单调序号。
pub async fn record_node_report_if_enabled(
    storage: &PgStorage,
    run_id: Uuid,
    params: BuildReportParams<'_>,
    cache: Option<&mut RunReportCache>,
) -> Option<u64> {
    let cache = cache?;
    let entry = build_node_report(storage, run_id, params).await;
    Some(cache.append_entry(storage, entry).await.seq)
}
