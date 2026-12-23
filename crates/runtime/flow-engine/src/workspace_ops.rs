//! 执行面工作区远程协同操作队列调度器（连接工作区与仓库/MCP 探针）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use flow_domain::validate_repo_url;
use flow_nodes::ActiveSandbox;
use flow_nodes::git::run_git_in_sandbox;
use flow_protocol::{McpServerSpec, SandboxSpec};
use flow_storage::WorkspaceOpRow;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::WorkflowEngine;
use crate::git_prep::resolve_repository_credential_env;
use crate::workspace_fs::handle_dir_op;

/// 认领并执行当前排队中的全部工作区协同操作，写回结果并唤醒控制面。
pub async fn process_pending_workspace_ops(engine: &WorkflowEngine) -> Result<usize, String> {
    let mut processed = 0usize;
    while let Some(op_row) = engine
        .storage()
        .workspace_ops()
        .claim_next_pending()
        .await
        .map_err(|e| e.to_string())?
    {
        processed += 1;
        let op_id = op_row.id;
        match handle_workspace_op(engine, &op_row).await {
            Ok(val) => {
                let _ = engine
                    .storage()
                    .workspace_ops()
                    .finish(op_id, true, Some(val), None)
                    .await;
            }
            Err(err) => {
                let _ = engine
                    .storage()
                    .workspace_ops()
                    .finish(op_id, false, None, Some(&flow_domain::redact_secrets(&err)))
                    .await;
            }
        }
        let _ = engine
            .storage()
            .event_bus()
            .notify_workspace_op_done(op_id)
            .await;
    }
    Ok(processed)
}

async fn handle_workspace_op(
    engine: &WorkflowEngine,
    row: &WorkspaceOpRow,
) -> Result<Value, String> {
    match row.target_type.as_str() {
        "repository" => handle_repository_op(engine, row).await,
        "mcp" => handle_mcp_op(engine, row).await,
        "run" => {
            let (ws, sbx, base_branch, env) = resolve_run_workspace(engine, row.target_id).await?;
            handle_dir_op(
                &ws,
                &sbx,
                base_branch.as_deref(),
                &env,
                &row.op,
                &row.payload,
            )
            .await
        }
        "sandbox" => match row.op.as_str() {
            "runtime_info" => {
                let default_img = std::env::var("ZHUYE_FLOW_SANDBOX_IMAGE")
                    .unwrap_or_else(|_| crate::sandbox_driver::DEFAULT_SANDBOX_IMAGE.to_string());
                let info = crate::sandbox_console::probe_docker_runtime(&default_img).await;
                serde_json::to_value(info).map_err(|e| e.to_string())
            }
            "top" | "logs" | "inspect" | "stats" => handle_sandbox_console_op(engine, row).await,
            _ => {
                let (ws, sbx) = resolve_sandbox_workspace(engine, row.target_id).await?;
                handle_dir_op(&ws, &sbx, None, &BTreeMap::new(), &row.op, &row.payload).await
            }
        },
        other => Err(format!("不支持的操作目标类型 `{other}`")),
    }
}

async fn handle_sandbox_console_op(
    engine: &WorkflowEngine,
    row: &WorkspaceOpRow,
) -> Result<Value, String> {
    let sbx = engine
        .storage()
        .sandboxes()
        .get_by_id(row.target_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "沙箱实例不存在".to_string())?;
    let cname = sbx
        .container_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "当前沙箱未绑定 Docker 容器".to_string())?;
    match row.op.as_str() {
        "top" => {
            let items = crate::sandbox_console::list_docker_top(cname).await?;
            Ok(json!({ "items": items }))
        }
        "logs" => {
            let tail = row.payload.get("tail").and_then(|v| v.as_u64()).unwrap_or(200) as usize;
            let ts = row.payload.get("timestamps").and_then(|v| v.as_bool()).unwrap_or(true);
            let items = crate::sandbox_console::read_docker_logs(cname, tail, ts).await?;
            Ok(json!({ "items": items }))
        }
        "inspect" => {
            let spec: SandboxSpec = serde_json::from_value(sbx.spec_json).unwrap_or_default();
            let hash = flow_domain::compute_sandbox_spec_hash(&spec);
            let snap = crate::sandbox_console::fetch_docker_inspect(cname, Some(&hash)).await?;
            let _ = engine
                .storage()
                .sandboxes()
                .update_runtime_snapshot(sbx.id, &snap, Some(&hash))
                .await;
            serde_json::to_value(snap).map_err(|e| e.to_string())
        }
        "stats" => {
            let sample = crate::sandbox_console::sample_docker_stats(cname).await?;
            let _ = engine.storage().sandboxes().update_stats(sbx.id, &sample).await;
            serde_json::to_value(sample).map_err(|e| e.to_string())
        }
        other => Err(format!("不支持的沙箱控制台操作 `{other}`")),
    }
}

async fn handle_repository_op(
    engine: &WorkflowEngine,
    row: &WorkspaceOpRow,
) -> Result<Value, String> {
    if row.op != "verify" {
        return Err(format!("repository 不支持的操作 `{}`", row.op));
    }
    let repo = engine
        .storage()
        .repositories()
        .get_by_id(row.target_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "代码仓库不存在".to_string())?;
    let remote = repo
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(repo.repo_url.as_str());
    let validated_url = validate_repo_url(remote)?;

    let mut env = BTreeMap::new();
    if let Some(cid) = repo.credential_id {
        resolve_repository_credential_env(engine, cid, &mut env)
            .await
            .map_err(|e| e.to_string())?;
    }
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sbx = ActiveSandbox::from_spec(&SandboxSpec::default(), tmp.path());
    let (code, stdout, stderr) = run_git_in_sandbox(
        &["ls-remote", "--heads", "--", &validated_url],
        tmp.path(),
        tmp.path(),
        &sbx,
        &env,
        Duration::from_secs(20),
        &CancellationToken::new(),
    )
    .await
    .map_err(|e| e.to_string())?;

    if code != 0 {
        return Err(format!("连接远程仓库失败: {}", stderr.trim()));
    }
    let branches: Vec<String> = stdout
        .lines()
        .filter_map(|line| line.split('\t').nth(1))
        .filter_map(|r| r.strip_prefix("refs/heads/"))
        .map(ToString::to_string)
        .take(50)
        .collect();
    Ok(json!({
        "reachable": true,
        "default_branch_present": branches.iter().any(|b| b == &repo.default_branch),
        "branches": branches,
    }))
}

async fn handle_mcp_op(engine: &WorkflowEngine, row: &WorkspaceOpRow) -> Result<Value, String> {
    if row.op != "probe" {
        return Err(format!("mcp 不支持的操作 `{}`", row.op));
    }
    let spec: McpServerSpec = if row.payload.get("spec").is_some() {
        serde_json::from_value(row.payload["spec"].clone())
            .map_err(|e| format!("MCP 配置格式无效: {e}"))?
    } else {
        let mcps = engine
            .storage()
            .catalog()
            .list_mcps(None)
            .await
            .map_err(|e| e.to_string())?;
        let found = mcps
            .into_iter()
            .find(|m| m.id == row.target_id)
            .ok_or_else(|| "MCP Server 不存在".to_string())?;
        serde_json::from_value(found.spec_json).map_err(|e| e.to_string())?
    };
    let tools = flow_harness::mcp_bridge::probe_mcp_server(&spec, &BTreeMap::new()).await?;
    Ok(json!({
        "ok": true,
        "tools_count": tools.len(),
        "tools": tools,
    }))
}

async fn resolve_run_workspace(
    engine: &WorkflowEngine,
    run_id: Uuid,
) -> Result<
    (
        PathBuf,
        ActiveSandbox,
        Option<String>,
        BTreeMap<String, String>,
    ),
    String,
> {
    let run = engine
        .storage()
        .runs()
        .get_by_id(run_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Run 不存在".to_string())?;

    let sbx_row = if let Some(sid) = run.sandbox_id {
        engine
            .storage()
            .sandboxes()
            .get_by_id(sid)
            .await
            .map_err(|e| e.to_string())?
    } else {
        engine
            .storage()
            .sandboxes()
            .get_for_run(run_id)
            .await
            .map_err(|e| e.to_string())?
    };

    let ws_dir = sbx_row
        .as_ref()
        .and_then(|r| r.workspace_path.as_deref())
        .map_or_else(
            || {
                engine
                    .config()
                    .workspace_base
                    .join(format!("run-{}", run.id.simple()))
            },
            PathBuf::from,
        );
    if !ws_dir.exists() {
        return Err("当前 Run 工作区尚未初始化或已被销毁".to_string());
    }

    let mut active = sbx_row
        .as_ref()
        .and_then(|r| serde_json::from_value::<SandboxSpec>(r.spec_json.clone()).ok())
        .map_or_else(
            || ActiveSandbox::from_spec(&SandboxSpec::default(), &ws_dir),
            |spec| ActiveSandbox::from_spec(&spec, &ws_dir),
        );
    if let Some(ref row) = sbx_row
        && row.status != "stopped"
        && row.status != "destroyed"
    {
        active.container_name = row.container_name.clone();
    }
    let env = engine.resolve_env_secrets(&run).await.unwrap_or_default();
    Ok((ws_dir, active, run.base_branch.clone(), env))
}

async fn resolve_sandbox_workspace(
    engine: &WorkflowEngine,
    sandbox_id: Uuid,
) -> Result<(PathBuf, ActiveSandbox), String> {
    let row = engine
        .storage()
        .sandboxes()
        .get_by_id(sandbox_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "沙盒实例不存在".to_string())?;
    let ws = row
        .workspace_path
        .as_deref()
        .map(PathBuf::from)
        .ok_or_else(|| "沙盒尚未分配工作区目录".to_string())?;
    if !ws.exists() {
        return Err("沙盒工作区目录不存在或已清理".to_string());
    }
    let spec: SandboxSpec = serde_json::from_value(row.spec_json.clone()).unwrap_or_default();
    let mut active = ActiveSandbox::from_spec(&spec, &ws);
    if row.status != "stopped" && row.status != "destroyed" {
        active.container_name = row.container_name;
    }
    Ok((ws, active))
}
