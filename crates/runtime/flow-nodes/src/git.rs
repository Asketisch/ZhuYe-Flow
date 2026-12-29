#![deny(warnings)]
//! Git 操作任务执行器（`executor = "git"`）。

use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use flow_domain::{validate_branch_name, validate_repo_url};
use flow_protocol::{FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec};
use tokio::process::Command;

use crate::git_auth::EphemeralGitAuth;
use crate::sandbox::{ActiveSandbox, build_docker_exec_command};
use crate::{
    NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_timeout,
    resolve_workspace_rel_path,
};

/// 确定性 Git 操作执行器。
pub struct GitExecutor;

/// 将 `.zhuye_flow_scratch/` 写入 `.git/info/exclude`，避免临时运行态与凭据文件被 `git add -A` 提交。
pub fn ensure_scratch_excluded(workspace_dir: &Path) {
    let info_dir = workspace_dir.join(".git").join("info");
    if !info_dir.is_dir() {
        return;
    }
    let exclude_path = info_dir.join("exclude");
    let current = std::fs::read_to_string(&exclude_path).unwrap_or_default();
    if current
        .lines()
        .any(|l| l.trim() == ".zhuye_flow_scratch/" || l.trim() == ".zhuye_flow_scratch")
    {
        return;
    }
    let mut updated = current;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(".zhuye_flow_scratch/\n");
    let _ = std::fs::write(&exclude_path, updated);
}

fn validate_git_remote(raw: &str) -> Result<String, NodeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err(NodeError::InvalidConfig(format!(
            "非法 Git remote 名称（禁止 `-` 开头或特殊字符）: `{raw}`"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_git_rel_dir(workspace_dir: &Path, raw: &str) -> Result<String, NodeError> {
    let trimmed = raw.trim();
    if trimmed == "." {
        return Ok(".".to_string());
    }
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(NodeError::InvalidConfig(format!(
            "非法 Git 目标路径（禁止 `-` 开头或为空）: `{raw}`"
        )));
    }
    let _ = resolve_workspace_rel_path(workspace_dir, trimmed)?;
    Ok(trimmed.to_string())
}

/// 在指定工作区或 Docker 沙箱内安全执行一次 Git 命令（可控制是否生成临时远端凭据）。
#[allow(clippy::too_many_arguments)]
pub async fn run_git_in_sandbox_with_auth(
    args: &[&str],
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox: &ActiveSandbox,
    env_map: &BTreeMap<String, String>,
    timeout: std::time::Duration,
    cancel: &tokio_util::sync::CancellationToken,
    use_remote_auth: bool,
) -> Result<(i32, String, String), NodeError> {
    run_git_in_sandbox_with_policy(
        args,
        workspace_dir,
        scratch_dir,
        sandbox,
        env_map,
        timeout,
        cancel,
        use_remote_auth,
        false,
    )
    .await
}

/// 在指定工作区或 Docker 沙箱内安全执行 Git 命令（仅管理员显式绑定 `local_path` 时传 `allow_file_protocol = true` 使用 `user`）。
#[allow(clippy::too_many_arguments)]
pub async fn run_git_in_sandbox_with_policy(
    args: &[&str],
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox: &ActiveSandbox,
    env_map: &BTreeMap<String, String>,
    timeout: std::time::Duration,
    cancel: &tokio_util::sync::CancellationToken,
    use_remote_auth: bool,
    allow_file_protocol: bool,
) -> Result<(i32, String, String), NodeError> {
    let auth = if use_remote_auth {
        Some(
            EphemeralGitAuth::prepare(workspace_dir, scratch_dir, sandbox, env_map, None, None)
                .await?,
        )
    } else {
        None
    };
    let mut owned_pairs: Vec<(String, String)> = match &auth {
        Some(a) => a.env_pairs.clone(),
        None => vec![
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_PAGER".to_string(), "cat".to_string()),
        ],
    };
    owned_pairs.push(("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()));
    let pair_refs: Vec<(&str, &str)> = owned_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    // 管理员显式绑定 local_path 时仅放行顶层 user 传输（仍拦截子模块递归 file://）。
    let file_policy = if allow_file_protocol {
        "protocol.file.allow=user"
    } else {
        "protocol.file.allow=never"
    };
    let mut hardened_args: Vec<&str> = vec!["-c", "core.hooksPath=/dev/null", "-c", file_policy];
    hardened_args.extend_from_slice(args);

    let (cmd, _env_guard) = if sandbox.uses_docker() {
        let cname = sandbox.container_name.as_deref().unwrap_or_default();
        build_docker_exec_command(cname, env_map, &pair_refs, "git", &hardened_args)
    } else {
        let mut c = Command::new("git");
        c.args(&hardened_args)
            .current_dir(workspace_dir)
            .envs(env_map)
            .envs(owned_pairs.iter().map(|(k, v)| (k, v)));
        (c, None)
    };
    owned_pairs.clear();
    let secret_vals: Vec<&str> = env_map.values().map(String::as_str).collect();
    let res = crate::cmd_exec::run_command_capped(cmd, timeout, cancel, &secret_vals).await;
    if let Some(a) = &auth {
        a.cleanup().await;
    }
    res
}

/// 在指定工作区或 Docker 沙箱内安全执行一次带临时凭据注入的 Git 命令。
#[allow(clippy::too_many_arguments)]
pub async fn run_git_in_sandbox(
    args: &[&str],
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox: &ActiveSandbox,
    env_map: &BTreeMap<String, String>,
    timeout: std::time::Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(i32, String, String), NodeError> {
    run_git_in_sandbox_with_auth(
        args,
        workspace_dir,
        scratch_dir,
        sandbox,
        env_map,
        timeout,
        cancel,
        true,
    )
    .await
}

async fn run_git(
    args: &[&str],
    ctx: &NodeRunContext,
    timeout: std::time::Duration,
    use_remote_auth: bool,
) -> Result<(i32, String, String), NodeError> {
    run_git_in_sandbox_with_auth(
        args,
        &ctx.workspace_dir,
        &ctx.scratch_dir,
        &ctx.sandbox,
        &ctx.env,
        timeout,
        &ctx.cancel,
        use_remote_auth,
    )
    .await
}

#[async_trait]
impl NodeExecutor for GitExecutor {
    fn kind(&self) -> &'static str {
        "git"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let action = ctx
            .rendered_config
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("status");
        let timeout = resolve_timeout(node, 120);
        let needs_remote_auth = matches!(action, "clone" | "fetch" | "pull" | "push");

        let args: Vec<String> = match action {
            "status" => vec!["status".to_string(), "--short".to_string()],
            "diff" => {
                let mut v = vec!["diff".to_string()];
                if ctx
                    .rendered_config
                    .get("stat")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false)
                {
                    v.push("--stat".to_string());
                }
                v
            }
            "branch" => vec![
                "rev-parse".to_string(),
                "--abbrev-ref".to_string(),
                "HEAD".to_string(),
            ],
            "checkout" => {
                let raw_branch = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git checkout 缺少 branch".to_string())
                    })?;
                let branch = validate_branch_name(raw_branch).map_err(NodeError::InvalidConfig)?;
                let create = ctx
                    .rendered_config
                    .get("create")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if create {
                    vec!["checkout".to_string(), "-b".to_string(), branch]
                } else {
                    vec!["checkout".to_string(), branch]
                }
            }
            "clone" => {
                let raw_url = ctx
                    .rendered_config
                    .get("repo_url")
                    .or_else(|| ctx.rendered_config.get("url"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git clone 缺少 repo_url".to_string())
                    })?;
                let repo_url = validate_repo_url(raw_url).map_err(NodeError::InvalidConfig)?;
                let mut v = vec!["clone".to_string()];
                if let Some(b) = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    let br = validate_branch_name(b).map_err(NodeError::InvalidConfig)?;
                    v.push("--branch".to_string());
                    v.push(br);
                }
                let raw_dir = ctx
                    .rendered_config
                    .get("dir")
                    .and_then(|x| x.as_str())
                    .unwrap_or(".");
                let target_dir = validate_git_rel_dir(&ctx.workspace_dir, raw_dir)?;
                v.push("--".to_string());
                v.push(repo_url);
                v.push(target_dir);
                v
            }
            "fetch" => {
                let remote = validate_git_remote(
                    ctx.rendered_config
                        .get("remote")
                        .and_then(|x| x.as_str())
                        .unwrap_or("origin"),
                )?;
                vec![
                    "fetch".to_string(),
                    "--prune".to_string(),
                    "--".to_string(),
                    remote,
                ]
            }
            "pull" => {
                let remote = validate_git_remote(
                    ctx.rendered_config
                        .get("remote")
                        .and_then(|x| x.as_str())
                        .unwrap_or("origin"),
                )?;
                let mut v = vec![
                    "pull".to_string(),
                    "--ff-only".to_string(),
                    "--".to_string(),
                    remote,
                ];
                if let Some(b) = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    v.push(validate_branch_name(b).map_err(NodeError::InvalidConfig)?);
                }
                v
            }
            "push" => {
                let remote = validate_git_remote(
                    ctx.rendered_config
                        .get("remote")
                        .and_then(|x| x.as_str())
                        .unwrap_or("origin"),
                )?;
                let branch = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| NodeError::InvalidConfig("git push 缺少 branch".to_string()))?;
                let br = validate_branch_name(branch).map_err(NodeError::InvalidConfig)?;
                vec![
                    "push".to_string(),
                    "-u".to_string(),
                    "--".to_string(),
                    remote,
                    br,
                ]
            }
            "merge" => {
                let branch = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| NodeError::InvalidConfig("git merge 缺少 branch".to_string()))?;
                let br = validate_branch_name(branch).map_err(NodeError::InvalidConfig)?;
                vec!["merge".to_string(), "--no-edit".to_string(), br]
            }
            "log" => {
                let limit = ctx
                    .rendered_config
                    .get("limit")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(20)
                    .clamp(1, 100);
                vec![
                    "log".to_string(),
                    format!("-n{limit}"),
                    "--oneline".to_string(),
                ]
            }
            "worktree_list" => vec!["worktree".to_string(), "list".to_string()],
            "worktree_add" => {
                let raw_path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git worktree_add 缺少 path".to_string())
                    })?;
                let path = validate_git_rel_dir(&ctx.workspace_dir, raw_path)?;
                let branch = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git worktree_add 缺少 branch".to_string())
                    })?;
                let br = validate_branch_name(branch).map_err(NodeError::InvalidConfig)?;
                vec![
                    "worktree".to_string(),
                    "add".to_string(),
                    "-B".to_string(),
                    br,
                    "--".to_string(),
                    path,
                ]
            }
            "worktree_remove" => {
                let raw_path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git worktree_remove 缺少 path".to_string())
                    })?;
                let path = validate_git_rel_dir(&ctx.workspace_dir, raw_path)?;
                vec![
                    "worktree".to_string(),
                    "remove".to_string(),
                    "--force".to_string(),
                    "--".to_string(),
                    path,
                ]
            }
            "commit" => {
                let msg = ctx
                    .rendered_config
                    .get("message")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git commit 缺少 message".to_string())
                    })?;
                // 修复原因：先确保 `.zhuye_flow_scratch/` 写入 exclude 且使用 pathspec 显式排除，
                // 同时 commit 不创建临时凭据脚本，彻底杜绝将 SSH 私钥或 Token 提交进 Git 历史。
                ensure_scratch_excluded(&ctx.workspace_dir);
                let (add_code, _, add_err) = run_git(
                    &["add", "-A", "--", ".", ":(exclude).zhuye_flow_scratch"],
                    &ctx,
                    timeout,
                    false,
                )
                .await?;
                if add_code != 0 {
                    return Err(NodeError::Execution(format!("git add 失败: {add_err}")));
                }
                vec!["commit".to_string(), "-m".to_string(), msg.to_string()]
            }
            other => {
                return Err(NodeError::InvalidConfig(format!(
                    "不支持的 git action: {other}"
                )));
            }
        };

        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, stdout, stderr) = run_git(&arg_refs, &ctx, timeout, needs_remote_auth).await?;

        let (out_prev, out_trunc) =
            flow_domain::truncate_preview_utf8(&stdout, flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES);
        let (err_prev, err_trunc) =
            flow_domain::truncate_preview_utf8(&stderr, flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES);
        let mut ev = FlowEvent::new(
            ctx.run_id,
            Some(node.id.clone()),
            FlowEventCategory::Tool,
            format!("git.{action}"),
            serde_json::json!({
                "exit_code": code,
                "stdout": out_prev,
                "stderr": err_prev,
            }),
        );
        ev.attempt = Some(ctx.attempt);
        ev.truncated = out_trunc || err_trunc;
        let _ = ctx.event_tx.send(ev).await;

        if code != 0 {
            return Err(NodeError::Execution(format!(
                "git {action} 失败（exit_code={code}）: {stderr}"
            )));
        }

        let mut outputs = BTreeMap::new();
        outputs.insert("action".to_string(), serde_json::json!(action));
        outputs.insert("stdout".to_string(), serde_json::json!(stdout.clone()));
        outputs.insert(
            "dirty".to_string(),
            serde_json::json!(!stdout.trim().is_empty()),
        );

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: format!("git {action} 完成"),
                summary: Some(stdout),
                ..Default::default()
            }),
            usage: Default::default(),
            capability_request: None,
            subflow_request: None,
        })
    }
}
