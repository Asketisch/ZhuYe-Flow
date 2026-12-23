#![deny(warnings)]
//! Git 操作任务执行器（`executor = "git"`）。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use async_trait::async_trait;
use flow_domain::{validate_branch_name, validate_repo_url};
use flow_protocol::{FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec};
use tokio::process::Command;
use zhuye_sanitize::redact_string;

use crate::git_auth::EphemeralGitAuth;
use crate::sandbox::{ActiveSandbox, build_docker_exec_command};
use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_timeout};

/// 确定性 Git 操作执行器。
pub struct GitExecutor;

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
    let auth =
        EphemeralGitAuth::prepare(workspace_dir, scratch_dir, sandbox, env_map, None, None).await?;
    let pair_refs: Vec<(&str, &str)> = auth
        .env_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let mut cmd = if sandbox.uses_docker() {
        let cname = sandbox.container_name.as_deref().unwrap_or_default();
        build_docker_exec_command(cname, env_map, &pair_refs, "git", args)
    } else {
        let mut c = Command::new("git");
        c.args(args)
            .current_dir(workspace_dir)
            .envs(env_map)
            .envs(auth.env_pairs.iter().map(|(k, v)| (k, v)));
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn()?;
    let res = tokio::select! {
        _ = cancel.cancelled() => {
            auth.cleanup().await;
            return Err(NodeError::Cancelled);
        }
        r = tokio::time::timeout(timeout, child.wait_with_output()) => r,
    };
    auth.cleanup().await;

    let out = match res {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(NodeError::Io(e)),
        Err(_) => return Err(NodeError::Timeout(timeout.as_secs())),
    };
    Ok((
        out.status.code().unwrap_or(-1),
        redact_string(&String::from_utf8_lossy(&out.stdout)),
        redact_string(&String::from_utf8_lossy(&out.stderr)),
    ))
}

async fn run_git(
    args: &[&str],
    ctx: &NodeRunContext,
    timeout: std::time::Duration,
) -> Result<(i32, String, String), NodeError> {
    run_git_in_sandbox(
        args,
        &ctx.workspace_dir,
        &ctx.scratch_dir,
        &ctx.sandbox,
        &ctx.env,
        timeout,
        &ctx.cancel,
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
                v.push("--".to_string());
                v.push(repo_url);
                let target_dir = ctx
                    .rendered_config
                    .get("dir")
                    .and_then(|x| x.as_str())
                    .unwrap_or(".");
                v.push(target_dir.to_string());
                v
            }
            "fetch" => {
                let remote = ctx
                    .rendered_config
                    .get("remote")
                    .and_then(|x| x.as_str())
                    .unwrap_or("origin");
                vec![
                    "fetch".to_string(),
                    "--prune".to_string(),
                    remote.to_string(),
                ]
            }
            "pull" => {
                let remote = ctx
                    .rendered_config
                    .get("remote")
                    .and_then(|x| x.as_str())
                    .unwrap_or("origin");
                let mut v = vec![
                    "pull".to_string(),
                    "--ff-only".to_string(),
                    remote.to_string(),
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
                let remote = ctx
                    .rendered_config
                    .get("remote")
                    .and_then(|x| x.as_str())
                    .unwrap_or("origin");
                let branch = ctx
                    .rendered_config
                    .get("branch")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| NodeError::InvalidConfig("git push 缺少 branch".to_string()))?;
                let br = validate_branch_name(branch).map_err(NodeError::InvalidConfig)?;
                vec!["push".to_string(), "-u".to_string(), remote.to_string(), br]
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
                let path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git worktree_add 缺少 path".to_string())
                    })?;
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
                    path.to_string(),
                ]
            }
            "worktree_remove" => {
                let path = ctx
                    .rendered_config
                    .get("path")
                    .and_then(|x| x.as_str())
                    .ok_or_else(|| {
                        NodeError::InvalidConfig("git worktree_remove 缺少 path".to_string())
                    })?;
                vec![
                    "worktree".to_string(),
                    "remove".to_string(),
                    "--force".to_string(),
                    path.to_string(),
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
                let (add_code, _, add_err) = run_git(&["add", "-A"], &ctx, timeout).await?;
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
        let (code, stdout, stderr) = run_git(&arg_refs, &ctx, timeout).await?;

        let (out_prev, out_trunc) = flow_domain::truncate_preview_utf8(
            &stdout,
            flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
        );
        let (err_prev, err_trunc) = flow_domain::truncate_preview_utf8(
            &stderr,
            flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
        );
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
        })
    }
}
