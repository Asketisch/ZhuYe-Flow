//! 工作区 Git 差异检查、提交历史读取与沙箱命令终端执行实现。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use flow_domain::redact_secrets;
use flow_nodes::ActiveSandbox;
use flow_nodes::git::run_git_in_sandbox;
use flow_nodes::shell::run_sandboxed_shell_in;
use flow_protocol::{WorkspaceDiffSummary, WorkspaceExecResult, WorkspaceGitChange};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// 按工作区规范路径获取进程内异步互斥锁，序列化并发 Git 读写与快照恢复。
pub fn workspace_git_lock(workspace_dir: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<Mutex<()>>>>,
    > = OnceLock::new();
    let key = std::fs::canonicalize(workspace_dir).unwrap_or_else(|_| workspace_dir.to_path_buf());
    let map = LOCKS.get_or_init(Default::default);
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(key)
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

async fn git_query(
    args: &[&str],
    workspace_dir: &Path,
    scratch: &Path,
    sandbox: &ActiveSandbox,
    env: &BTreeMap<String, String>,
) -> Result<(i32, String), String> {
    let (code, stdout, _) = run_git_in_sandbox(
        args,
        workspace_dir,
        scratch,
        sandbox,
        env,
        Duration::from_secs(15),
        &CancellationToken::new(),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok((code, stdout))
}

/// 统计工作区 Git 变更状态与 Unified Diff。
pub async fn compute_git_diff(
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    base_branch: Option<&str>,
    env: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let _lock = workspace_git_lock(workspace_dir);
    let _guard = _lock.lock().await;
    let scratch = workspace_dir.join(".zhuye_flow_scratch").join("ops");
    tokio::fs::create_dir_all(&scratch)
        .await
        .map_err(|e| e.to_string())?;

    let (is_git, _) = git_query(
        &["rev-parse", "--is-inside-work-tree"],
        workspace_dir,
        &scratch,
        sandbox,
        env,
    )
    .await?;
    if is_git != 0 {
        return Ok(json!(WorkspaceDiffSummary::default()));
    }
    let (_, br_out) = git_query(
        &["rev-parse", "--abbrev-ref", "HEAD"],
        workspace_dir,
        &scratch,
        sandbox,
        env,
    )
    .await
    .unwrap_or_default();
    let (_, sha_out) = git_query(
        &["rev-parse", "HEAD"],
        workspace_dir,
        &scratch,
        sandbox,
        env,
    )
    .await
    .unwrap_or_default();
    let (_, st_out) = git_query(
        &[
            "status",
            "--porcelain=v1",
            "--",
            ".",
            ":(exclude).zhuye_flow_scratch",
        ],
        workspace_dir,
        &scratch,
        sandbox,
        env,
    )
    .await
    .unwrap_or_default();
    let (_, mut diff_out) = git_query(
        &["diff", "--", ".", ":(exclude).zhuye_flow_scratch"],
        workspace_dir,
        &scratch,
        sandbox,
        env,
    )
    .await
    .unwrap_or_default();

    let mut ahead_count = 0u64;
    if let Some(base) = base_branch {
        if let Ok((0, cnt_s)) = git_query(
            &["rev-list", "--count", &format!("origin/{base}..HEAD")],
            workspace_dir,
            &scratch,
            sandbox,
            env,
        )
        .await
        {
            ahead_count = cnt_s.trim().parse().unwrap_or(0);
        }
        if diff_out.trim().is_empty()
            && ahead_count > 0
            && let Ok((0, commit_diff)) = git_query(
                &["diff", &format!("origin/{base}...HEAD")],
                workspace_dir,
                &scratch,
                sandbox,
                env,
            )
            .await
        {
            diff_out = commit_diff;
        }
    }
    let changes = st_out
        .lines()
        .filter(|l| l.len() >= 4)
        .map(|l| WorkspaceGitChange {
            index_status: l[..1].to_string(),
            worktree_status: l[1..2].to_string(),
            path: l[3..].trim().to_string(),
        })
        .collect();
    let (diff_out, diff_truncated) = flow_domain::truncate_preview_utf8(&diff_out, 256 * 1024);
    let unified_diff = if diff_truncated {
        format!("{diff_out}\n... [diff 已截断]")
    } else {
        diff_out
    };
    Ok(json!(WorkspaceDiffSummary {
        is_git_repo: true,
        branch: Some(br_out.trim().to_string()).filter(|s| !s.is_empty()),
        head_sha: Some(sha_out.trim().to_string()).filter(|s| !s.is_empty()),
        base_branch: base_branch.map(ToString::to_string),
        ahead_count,
        changes,
        unified_diff,
    }))
}

/// 读取最近 30 条 Git 提交历史记录。
pub async fn compute_git_log(
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    env: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let _lock = workspace_git_lock(workspace_dir);
    let _guard = _lock.lock().await;
    let scratch = workspace_dir.join(".zhuye_flow_scratch").join("ops");
    tokio::fs::create_dir_all(&scratch)
        .await
        .map_err(|e| e.to_string())?;
    let (_, out, _) = run_git_in_sandbox(
        &["log", "-n30", "--pretty=format:%H\t%an\t%aI\t%s"],
        workspace_dir,
        &scratch,
        sandbox,
        env,
        Duration::from_secs(10),
        &CancellationToken::new(),
    )
    .await
    .map_err(|e| e.to_string())?;
    let commits: Vec<Value> = out
        .lines()
        .filter_map(|l| {
            let mut cols = l.splitn(4, '\t');
            Some(json!({
                "sha": cols.next()?,
                "author": cols.next()?,
                "date": cols.next()?,
                "subject": cols.next()?,
            }))
        })
        .collect();
    Ok(json!({ "commits": commits }))
}

/// 在沙箱内部安全执行命令并返回脱敏后的标准输出/错误流。
pub async fn exec_in_workspace(
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    env: &BTreeMap<String, String>,
    payload: &Value,
) -> Result<Value, String> {
    let command = payload
        .get("command")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("缺少待执行命令 command")?;
    let timeout_secs = payload
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(60)
        .clamp(1, 300);
    let scratch = workspace_dir.join(".zhuye_flow_scratch").join("exec");
    let started = Instant::now();
    let cancel = CancellationToken::new();
    let res = run_sandboxed_shell_in(
        command,
        workspace_dir,
        &scratch,
        sandbox,
        env,
        Duration::from_secs(timeout_secs),
        &cancel,
    )
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;
    let scrub_with_secrets = |raw: &str| {
        let mut s = raw.to_string();
        for sec in env.values() {
            if sec.len() >= 4 {
                s = s.replace(sec, "***");
            }
        }
        redact_secrets(&s)
    };
    match res {
        Ok(out) => Ok(json!(WorkspaceExecResult {
            exit_code: out.exit_code,
            stdout: scrub_with_secrets(&out.stdout),
            stderr: scrub_with_secrets(&out.stderr),
            duration_ms,
            timed_out: false,
        })),
        Err(flow_nodes::NodeError::Timeout(_)) => Ok(json!(WorkspaceExecResult {
            exit_code: -1,
            stdout: String::new(),
            stderr: format!("命令执行超时（{timeout_secs}s）"),
            duration_ms,
            timed_out: true,
        })),
        Err(e) => Err(e.to_string()),
    }
}
