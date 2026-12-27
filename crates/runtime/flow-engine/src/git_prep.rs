//! Run 启动前自动 Git 代码仓库检出、工作分支创建与凭据上下文注入。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use flow_domain::{generate_work_branch, validate_branch_name};
use flow_nodes::ActiveSandbox;
use flow_nodes::git::run_git_in_sandbox;
use flow_protocol::{CredentialScope, FlowEventCategory, RunGitContext, WorkflowSnapshot};
use flow_storage::{RepositoryRow, RunRow};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::state::emit_flow_event;
use crate::{EngineError, WorkflowEngine};

/// 解析当前 Run 关联的 Git 代码仓库（优先取 Run 显式字段，其次取工作流元数据 `repository_ref`）。
async fn resolve_target_repository(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
) -> Result<Option<RepositoryRow>, EngineError> {
    if let Some(repo_id) = run.repository_id {
        let row = engine.storage().repositories().get_by_id(repo_id).await?;
        if row.is_none() {
            return Err(EngineError::Domain(format!(
                "Run 绑定的代码仓库 `{repo_id}` 不存在"
            )));
        }
        return Ok(row);
    }
    if let (Some(pid), Some(repo_ref)) = (
        run.project_id,
        snapshot
            .workflow
            .metadata
            .repository_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let row = engine
            .storage()
            .repositories()
            .find_by_ref(pid, repo_ref)
            .await?;
        if row.is_none() {
            return Err(EngineError::Domain(format!(
                "工作流指定的仓库 `{repo_ref}` 在当前项目下不存在"
            )));
        }
        return Ok(row);
    }
    Ok(None)
}

/// 若仓库配置了绑定凭据，解密后注入非交互式 Git 凭据环境变量（绝不落盘进快照）。
pub async fn resolve_repository_credential_env(
    engine: &WorkflowEngine,
    cred_id: Uuid,
    env: &mut BTreeMap<String, String>,
) -> Result<(), EngineError> {
    let Some(vault) = &engine.config().vault else {
        return Ok(());
    };
    let Some(row) = engine
        .storage()
        .credentials()
        .get_secret_by_id(cred_id)
        .await?
    else {
        return Ok(());
    };
    let scope = match row.scope.as_str() {
        "user_personal" => CredentialScope::UserPersonal,
        "project_shared" => CredentialScope::ProjectShared,
        "platform_shared" => CredentialScope::PlatformShared,
        _ => return Ok(()),
    };
    if let Ok(bytes) = vault.decrypt(row.id, scope, row.key_version, &row.encrypted_payload)
        && let Ok(secret) = String::from_utf8(bytes)
    {
        if row.kind.contains("ssh") || secret.contains("PRIVATE KEY") {
            env.insert("ZHUYE_FLOW_GIT_SSH_KEY".to_string(), secret);
        } else {
            env.insert("ZHUYE_FLOW_GIT_TOKEN".to_string(), secret);
        }
    }
    Ok(())
}

/// 为当前 Run 准备工作区代码仓库检出与隔离工作分支，并写回模板上下文变量。
pub async fn prepare_run_repository(
    engine: &WorkflowEngine,
    run: &mut RunRow,
    snapshot: &WorkflowSnapshot,
    decrypted_env: &mut BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
) -> Result<(), EngineError> {
    let Some(repo) = resolve_target_repository(engine, run, snapshot).await? else {
        return Ok(());
    };

    let local_override = repo
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (remote_source, allow_local) = match local_override {
        Some(lp) => (lp, true),
        None => (repo.repo_url.as_str(), false),
    };
    let repo_url = flow_domain::validate_repo_url_with_policy(remote_source, allow_local)
        .map_err(EngineError::Domain)?;

    if let Some(cid) = repo.credential_id {
        resolve_repository_credential_env(engine, cid, decrypted_env).await?;
    }

    let base_branch = run
        .base_branch
        .as_deref()
        .or(snapshot.workflow.metadata.default_base_branch.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(repo.default_branch.as_str());
    let base_branch = validate_branch_name(base_branch).map_err(EngineError::Domain)?;

    let work_branch = match run
        .work_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(wb) => validate_branch_name(wb).map_err(EngineError::Domain)?,
        None => generate_work_branch(&repo.work_branch_prefix, run.id),
    };

    let scratch_dir = workspace_dir.join(".zhuye_flow_scratch").join("git_prep");
    tokio::fs::create_dir_all(&scratch_dir).await?;
    let timeout = Duration::from_secs(180);

    let has_git = workspace_dir.join(".git").exists();
    if !has_git {
        run_git_checked(
            &["init"],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
            "初始化工作区 Git 仓库",
        )
        .await?;
        let _ = run_git_in_sandbox(
            &["remote", "remove", "origin"],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
        )
        .await;
        run_git_checked(
            &["remote", "add", "origin", &repo_url],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
            "绑定 origin 远端仓库",
        )
        .await?;
        let refspec = format!("+refs/heads/{base_branch}:refs/remotes/origin/{base_branch}");
        let fetch_res = flow_nodes::git::run_git_in_sandbox_with_policy(
            &["fetch", "--depth=100", "origin", &refspec],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
            true,
            allow_local,
        )
        .await
        .map_err(|e| EngineError::Execution(e.to_string()))?;
        if fetch_res.0 != 0 {
            return Err(EngineError::Execution(format!(
                "拉取仓库 `{}` 分支 `{base_branch}` 失败: {}",
                repo.name,
                fetch_res.2.trim()
            )));
        }
        let target_ref = format!("refs/remotes/origin/{base_branch}");
        run_git_checked(
            &["checkout", "-f", "-B", &work_branch, &target_ref],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
            "切出工作分支",
        )
        .await?;
    } else {
        let _ = run_git_in_sandbox(
            &["remote", "set-url", "origin", &repo_url],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
        )
        .await;
        let _ = flow_nodes::git::run_git_in_sandbox_with_policy(
            &["fetch", "--prune", "origin"],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
            true,
            allow_local,
        )
        .await;
        let exists_local = run_git_in_sandbox(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{work_branch}"),
            ],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
        )
        .await
        .is_ok_and(|(code, _, _)| code == 0);
        if exists_local {
            run_git_checked(
                &["checkout", &work_branch],
                workspace_dir,
                &scratch_dir,
                sandbox,
                decrypted_env,
                timeout,
                cancel,
                "切换回已有工作分支",
            )
            .await?;
        } else {
            let origin_ref = format!("refs/remotes/origin/{base_branch}");
            let has_origin_ref = run_git_in_sandbox(
                &["rev-parse", "--verify", "--quiet", &origin_ref],
                workspace_dir,
                &scratch_dir,
                sandbox,
                decrypted_env,
                timeout,
                cancel,
            )
            .await
            .is_ok_and(|(code, _, _)| code == 0);
            if has_origin_ref {
                run_git_checked(
                    &["checkout", "-B", &work_branch, &origin_ref],
                    workspace_dir,
                    &scratch_dir,
                    sandbox,
                    decrypted_env,
                    timeout,
                    cancel,
                    "基于远端主干切出工作分支",
                )
                .await?;
            } else {
                run_git_checked(
                    &["checkout", "-B", &work_branch],
                    workspace_dir,
                    &scratch_dir,
                    sandbox,
                    decrypted_env,
                    timeout,
                    cancel,
                    "基于当前提交创建工作分支",
                )
                .await?;
            }
        }
    }

    flow_nodes::git::ensure_scratch_excluded(workspace_dir);

    let _ = run_git_in_sandbox(
        &["config", "user.name", "ZhuYe-Flow Bot"],
        workspace_dir,
        &scratch_dir,
        sandbox,
        decrypted_env,
        timeout,
        cancel,
    )
    .await;
    let _ = run_git_in_sandbox(
        &["config", "user.email", "flow@zhuye.local"],
        workspace_dir,
        &scratch_dir,
        sandbox,
        decrypted_env,
        timeout,
        cancel,
    )
    .await;

    let head_sha = run_git_in_sandbox(
        &["rev-parse", "HEAD"],
        workspace_dir,
        &scratch_dir,
        sandbox,
        decrypted_env,
        timeout,
        cancel,
    )
    .await
    .ok()
    .filter(|(code, _, _)| *code == 0)
    .map(|(_, out, _)| out.trim().to_string())
    .filter(|s| !s.is_empty());

    engine
        .storage()
        .runs()
        .set_git_context(
            run.id,
            Some(repo.id),
            Some(&base_branch),
            Some(&work_branch),
            head_sha.as_deref(),
        )
        .await?;
    run.repository_id = Some(repo.id);
    run.base_branch = Some(base_branch.clone());
    run.work_branch = Some(work_branch.clone());
    run.git_commit_sha = head_sha.clone();

    let checkout_dir = if sandbox.uses_docker() {
        "/workspace".to_string()
    } else {
        workspace_dir.to_string_lossy().into_owned()
    };

    let git_ctx = RunGitContext {
        repository_id: repo.id,
        repository_name: repo.name.clone(),
        repo_url: repo.repo_url.clone(),
        base_branch: base_branch.clone(),
        work_branch: work_branch.clone(),
        checkout_dir: checkout_dir.clone(),
        commit_sha: head_sha.clone(),
    };

    if let Some(obj) = run.variables.as_object_mut() {
        obj.insert("repository".to_string(), json!(git_ctx));
        obj.insert(
            "base_branch".to_string(),
            Value::String(base_branch.clone()),
        );
        obj.insert(
            "work_branch".to_string(),
            Value::String(work_branch.clone()),
        );
        if let Some(sha) = &head_sha {
            obj.insert("git_commit_sha".to_string(), Value::String(sha.clone()));
        }
    }

    decrypted_env.insert("ZHUYE_FLOW_REPO_NAME".to_string(), repo.name.clone());
    decrypted_env.insert("ZHUYE_FLOW_BASE_BRANCH".to_string(), base_branch.clone());
    decrypted_env.insert("ZHUYE_FLOW_WORK_BRANCH".to_string(), work_branch.clone());
    decrypted_env.insert(
        "ZHUYE_FLOW_WORK_BRANCHES".to_string(),
        format!("{checkout_dir}\t{work_branch}\t{base_branch}"),
    );

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Tool,
        "git.workspace_prepared",
        json!({
            "repository_id": repo.id,
            "repository_name": repo.name,
            "base_branch": base_branch,
            "work_branch": work_branch,
            "commit_sha": head_sha,
        }),
    )
    .await;

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_git_checked(
    args: &[&str],
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox: &ActiveSandbox,
    env: &BTreeMap<String, String>,
    timeout: Duration,
    cancel: &CancellationToken,
    label: &str,
) -> Result<String, EngineError> {
    let (code, stdout, stderr) = run_git_in_sandbox(
        args,
        workspace_dir,
        scratch_dir,
        sandbox,
        env,
        timeout,
        cancel,
    )
    .await
    .map_err(|e| EngineError::Execution(format!("{label} 异常: {e}")))?;
    if code != 0 {
        return Err(EngineError::Execution(format!(
            "{label} 失败（exit_code={code}）: {}",
            stderr.trim()
        )));
    }
    Ok(stdout)
}

/// 读取工作区当前 Git HEAD 提交 SHA（非 Git 仓库或无提交时安全返回 `None`）。
pub async fn read_workspace_git_head(workspace_dir: &Path) -> Option<String> {
    if !workspace_dir.join(".git").exists() {
        return None;
    }
    let fut = tokio::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(workspace_dir)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(3), fut)
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.is_empty() { None } else { Some(sha) }
}
