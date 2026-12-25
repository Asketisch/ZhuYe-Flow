//! 工作区文件系统、Git Diff/Log 与沙箱内命令执行操作实现。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use flow_domain::{redact_secrets, validate_workspace_rel_path};
use flow_nodes::ActiveSandbox;
use flow_protocol::{WorkspaceFileContent, WorkspaceSearchHit, WorkspaceTreeEntry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::workspace_git::{compute_git_diff, compute_git_log, exec_in_workspace};

const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_TREE_ENTRIES: usize = 5000;

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn resolve_contained_path(root: &Path, rel: &str, allow_missing: bool) -> Result<PathBuf, String> {
    let clean_rel = validate_workspace_rel_path(rel, true)?;
    if clean_rel.components().any(|c| {
        matches!(
            c,
            std::path::Component::Normal(seg)
                if seg.to_string_lossy().eq_ignore_ascii_case(".zhuye_flow_scratch")
        )
    }) {
        return Err("禁止读写运行态隔离目录 `.zhuye_flow_scratch`".to_string());
    }
    let canon_root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut cur = root.to_path_buf();
    for comp in clean_rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            cur.push(seg);
            if let Ok(meta) = std::fs::symlink_metadata(&cur)
                && meta.file_type().is_symlink()
            {
                return Err("路径包含符号链接，已拦截".to_string());
            }
        }
    }
    let full = root.join(&clean_rel);
    if full.exists() {
        let canon = std::fs::canonicalize(&full).map_err(|e| e.to_string())?;
        if !canon.starts_with(&canon_root) {
            return Err("路径符号链接越权，已拦截".to_string());
        }
        return Ok(full);
    }
    if !allow_missing {
        return Err(format!("文件 `{rel}` 不存在"));
    }
    let mut probe = full.as_path();
    while !probe.exists() {
        match probe.parent() {
            Some(p) => probe = p,
            None => break,
        }
    }
    if probe.exists() {
        let canon_parent = std::fs::canonicalize(probe).map_err(|e| e.to_string())?;
        if !canon_parent.starts_with(&canon_root) {
            return Err("父目录越权，已拦截".to_string());
        }
    }
    Ok(full)
}

/// 分派具体工作区操作（树列表、文件读取、乐观锁保存、文本搜索、Git Diff/Log、命令执行）。
pub async fn handle_dir_op(
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    base_branch: Option<&str>,
    env: &BTreeMap<String, String>,
    op: &str,
    payload: &Value,
) -> Result<Value, String> {
    match op {
        "tree" => {
            let sub = payload.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let base = if sub.trim().is_empty() {
                workspace_dir.to_path_buf()
            } else {
                resolve_contained_path(workspace_dir, sub, false)?
            };
            let mut entries = Vec::new();
            collect_tree(workspace_dir, &base, &mut entries)?;
            Ok(json!({ "entries": entries }))
        }
        "read_file" => read_workspace_file(workspace_dir, payload).await,
        "write_file" => write_workspace_file(workspace_dir, payload).await,
        "search" => {
            let query = payload
                .get("q")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("搜索关键词 q 不能为空")?;
            let mut hits = Vec::new();
            search_files(workspace_dir, workspace_dir, query, &mut hits)?;
            Ok(json!({ "hits": hits }))
        }
        "diff" => compute_git_diff(workspace_dir, sandbox, base_branch, env).await,
        "git_log" => compute_git_log(workspace_dir, sandbox, env).await,
        "exec" => exec_in_workspace(workspace_dir, sandbox, env, payload).await,
        other => Err(format!("不支持的工作区操作 `{other}`")),
    }
}

async fn read_workspace_file(workspace_dir: &Path, payload: &Value) -> Result<Value, String> {
    let rel = payload
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("缺少 path 参数")?;
    let full = resolve_contained_path(workspace_dir, rel, false)?;
    let meta = tokio::fs::metadata(&full)
        .await
        .map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_FILE_BYTES {
        return Err("文件超过 1 MiB 在线查看上限".to_string());
    }
    let bytes = tokio::fs::read(&full).await.map_err(|e| e.to_string())?;
    let sha = sha256_hex(&bytes);
    let is_text = !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok();
    let content = if is_text {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        String::new()
    };
    Ok(json!(WorkspaceFileContent {
        path: rel.to_string(),
        sha256: sha,
        size_bytes: bytes.len() as u64,
        is_text,
        content,
    }))
}

async fn write_workspace_file(workspace_dir: &Path, payload: &Value) -> Result<Value, String> {
    let rel = payload
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("缺少 path 参数")?;
    let content = payload
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or("缺少 content 参数")?;
    if content.len() > MAX_FILE_BYTES {
        return Err("文本正文超过 1 MiB 限制".to_string());
    }
    let expected = payload
        .get("expected_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let clean_rel = validate_workspace_rel_path(rel, false)?;
    let full = resolve_contained_path(workspace_dir, &clean_rel.to_string_lossy(), true)?;
    if full.exists() {
        if expected == "missing" {
            return Err(format!("文件 `{rel}` 已存在"));
        }
        let old = tokio::fs::read(&full).await.map_err(|e| e.to_string())?;
        let cur_sha = sha256_hex(&old);
        if !expected.is_empty() && cur_sha != expected {
            return Err("文件已被并发修改（SHA-256 冲突），请刷新后重试".to_string());
        }
    } else if expected != "missing" && !expected.is_empty() {
        return Err("目标文件不存在，新建文件请传 expected_sha256=\"missing\"".to_string());
    }
    if let Some(parent) = full.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let tmp_name = format!(".zf-edit-{}.tmp", Uuid::new_v4().simple());
    let tmp_path = full.parent().unwrap_or(workspace_dir).join(tmp_name);
    tokio::fs::write(&tmp_path, content.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp_path, &full)
        .await
        .map_err(|e| e.to_string())?;
    let new_sha = sha256_hex(content.as_bytes());
    Ok(json!({ "ok": true, "path": rel, "sha256": new_sha }))
}

fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".zhuye_flow_scratch" | "node_modules" | "target" | ".venv" | "__pycache__"
    )
}

fn collect_tree(
    root: &Path,
    dir: &Path,
    entries: &mut Vec<WorkspaceTreeEntry>,
) -> Result<(), String> {
    if entries.len() >= MAX_TREE_ENTRIES {
        return Ok(());
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        if entries.len() >= MAX_TREE_ENTRIES {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_dir(&name) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if ft.is_dir() {
            entries.push(WorkspaceTreeEntry {
                path: rel_str,
                name,
                kind: "dir".to_string(),
                size_bytes: 0,
            });
            collect_tree(root, &path, entries)?;
        } else if ft.is_file() {
            let size = entry.metadata().map_or(0, |m| m.len());
            entries.push(WorkspaceTreeEntry {
                path: rel_str,
                name,
                kind: "file".to_string(),
                size_bytes: size,
            });
        }
    }
    Ok(())
}

fn search_files(
    root: &Path,
    dir: &Path,
    query: &str,
    hits: &mut Vec<WorkspaceSearchHit>,
) -> Result<(), String> {
    if hits.len() >= 200 {
        return Ok(());
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let q_lower = query.to_lowercase();
    for entry in rd.flatten() {
        if hits.len() >= 200 {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_ignored_dir(&name) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            search_files(root, &p, query, hits)?;
        } else if ft.is_file()
            && entry.metadata().is_ok_and(|m| m.len() <= 512 * 1024)
            && let Ok(text) = std::fs::read_to_string(&p)
        {
            let rel = p
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            for (idx, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&q_lower) {
                    let redacted = redact_secrets(line.trim());
                    let (snip, _) = flow_domain::truncate_preview_utf8(&redacted, 240);
                    hits.push(WorkspaceSearchHit {
                        path: rel.clone(),
                        line: idx + 1,
                        snippet: snip,
                    });
                    if hits.len() >= 200 {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}
