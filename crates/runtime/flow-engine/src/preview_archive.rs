#![deny(warnings)]
//! 静态构建产物预览站点归档器（将工作区 `dist/` 等产物安全写入 BlobStore 供在线预览）。

use std::path::Path;

use flow_domain::validate_workspace_rel_path;
use flow_protocol::WorkflowSnapshot;
use flow_storage::{PgStorage, RunRow};

/// 最大归档文件数与总字节上限（防止大体积构建物爆仓）。
const MAX_PREVIEW_FILES: usize = 250;
const MAX_PREVIEW_BYTES: usize = 32 * 1024 * 1024;

/// 若工作流声明了 `metadata.preview.enabled`，在 Run 成功时归档静态站点目录。
pub async fn archive_run_preview_if_enabled(
    storage: &PgStorage,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    workspace_dir: &Path,
) {
    let Some(preview) = &snapshot.workflow.metadata.preview else {
        return;
    };
    if !preview.enabled {
        return;
    }

    let source_rel = match validate_workspace_rel_path(&preview.source_path, true) {
        Ok(p) => p,
        Err(err) => {
            tracing::warn!(run_id = %run.id, error = %err, "静态预览源路径非法");
            return;
        }
    };
    let source_dir = workspace_dir.join(&source_rel);
    if !tokio::fs::try_exists(&source_dir).await.unwrap_or(false) {
        return;
    }
    // 禁止经预览源路径内的符号链接逃逸到宿主机目录归档任意文件。
    let mut cur = workspace_dir.to_path_buf();
    for comp in source_rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            cur.push(seg);
            if let Ok(meta) = std::fs::symlink_metadata(&cur)
                && meta.file_type().is_symlink()
            {
                tracing::warn!(run_id = %run.id, path = %preview.source_path, "静态预览源路径包含符号链接，已拒绝归档");
                return;
            }
        }
    }
    let (Ok(canon_ws), Ok(canon_src)) = (
        std::fs::canonicalize(workspace_dir),
        std::fs::canonicalize(&source_dir),
    ) else {
        return;
    };
    if !canon_src.starts_with(&canon_ws) {
        tracing::warn!(run_id = %run.id, path = %preview.source_path, "静态预览源路径逃逸出工作区边界，已拒绝归档");
        return;
    }

    let mut stack = vec![source_dir.clone()];
    let mut file_count: i32 = 0;
    let mut total_bytes: i64 = 0;

    while let Some(dir) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let Ok(ft) = entry.file_type().await else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            if !ft.is_file() || file_count as usize >= MAX_PREVIEW_FILES {
                continue;
            }
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            let remaining = MAX_PREVIEW_BYTES.saturating_sub(total_bytes as usize) as u64;
            if meta.len() > remaining {
                continue;
            }
            let Ok(bytes) = tokio::fs::read(&path).await else {
                continue;
            };
            if (total_bytes as usize) + bytes.len() > MAX_PREVIEW_BYTES {
                break;
            }
            let Ok(rel) = path.strip_prefix(&source_dir) else {
                continue;
            };
            let rel_posix = rel.to_string_lossy().replace('\\', "/");
            if storage
                .blob_store()
                .put_bytes(run.id, &format!("__preview/{rel_posix}"), &bytes)
                .await
                .is_ok()
            {
                file_count += 1;
                total_bytes += bytes.len() as i64;
            }
        }
    }

    let index_file = if preview.index_file.trim().is_empty() {
        "index.html".to_string()
    } else {
        preview.index_file.clone()
    };
    let status = if file_count > 0 { "ready" } else { "failed" };
    let node_id = preview.node_id.clone().unwrap_or_default();
    let source_str = source_rel.to_string_lossy().replace('\\', "/");
    let _ = storage
        .previews_mrs()
        .upsert_preview(
            run.id,
            run.project_id,
            &node_id,
            &source_str,
            &index_file,
            preview.spa_fallback,
            &format!("local://{}/__preview", run.id),
            file_count,
            total_bytes,
            status,
            None,
        )
        .await;
}
