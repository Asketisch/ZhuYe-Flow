//! 执行面工作区远程协同操作队列调度器（连接工作区与仓库/MCP 探针）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use flow_nodes::ActiveSandbox;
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
        "harness" => handle_harness_op(engine, row).await,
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
            let tail = row
                .payload
                .get("tail")
                .and_then(|v| v.as_u64())
                .unwrap_or(200) as usize;
            let ts = row
                .payload
                .get("timestamps")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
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
            let _ = engine
                .storage()
                .sandboxes()
                .update_stats(sbx.id, &sample)
                .await;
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
    let local_override = repo
        .local_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (remote, allow_local) =
        local_override.map_or((repo.repo_url.as_str(), false), |lp| (lp, true));
    let validated_url = flow_domain::validate_repo_url_with_policy(remote, allow_local)?;

    let mut env = BTreeMap::new();
    if let Some(cid) = repo.credential_id {
        resolve_repository_credential_env(engine, cid, &mut env)
            .await
            .map_err(|e| e.to_string())?;
    }
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sbx = ActiveSandbox::from_spec(&SandboxSpec::default(), tmp.path());
    let (code, stdout, stderr) = flow_nodes::git::run_git_in_sandbox_with_policy(
        &["ls-remote", "--heads", "--", &validated_url],
        tmp.path(),
        tmp.path(),
        &sbx,
        &env,
        Duration::from_secs(20),
        &CancellationToken::new(),
        true,
        allow_local,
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
    if matches!(spec.transport, flow_protocol::McpTransport::Stdio { .. }) {
        flow_harness::host_exec::ensure_host_exec_allowed("stdio MCP probe")?;
    }
    let tools = flow_harness::mcp_bridge::probe_mcp_server(&spec, &BTreeMap::new()).await?;
    Ok(json!({
        "ok": true,
        "tools_count": tools.len(),
        "tools": tools,
    }))
}

async fn handle_harness_op(engine: &WorkflowEngine, row: &WorkspaceOpRow) -> Result<Value, String> {
    if row.op != "probe" {
        return Err(format!("harness 不支持的操作 `{}`", row.op));
    }
    let harness_id = row
        .payload
        .get("harness_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少 harness_id 参数".to_string())?;

    if matches!(harness_id, "zhuye" | "mock") {
        return Ok(json!({
            "ok": true,
            "harness_id": harness_id,
            "available": true,
            "binary": "in-process",
            "version": env!("CARGO_PKG_VERSION"),
            "location": "in-process",
            "message": "内置进程引擎就绪",
        }));
    }

    let bin = flow_harness::ExternalProvider::from_id(harness_id)
        .map_or_else(|| harness_id.to_string(), |p| p.default_binary());

    let sandbox_id = row
        .payload
        .get("sandbox_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .or_else(|| (row.target_id != Uuid::nil()).then_some(row.target_id));

    if let Some(sid) = sandbox_id {
        let sbx = engine
            .storage()
            .sandboxes()
            .get_by_id(sid)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "目标沙箱不存在".to_string())?;
        let cname = sbx
            .container_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "目标沙箱未绑定运行中的 Docker 容器".to_string())?;
        if matches!(sbx.status.as_str(), "stopped" | "destroyed" | "paused") {
            return Ok(json!({
                "ok": true,
                "harness_id": harness_id,
                "available": false,
                "binary": bin,
                "version": Value::Null,
                "location": format!("docker:{cname}"),
                "message": format!("沙箱容器当前状态为 `{}`，请先启动沙箱后再探测", sbx.status),
            }));
        }
        let out = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::process::Command::new("docker")
                .args([
                    "exec",
                    cname,
                    "sh",
                    "-lc",
                    "command -v \"$1\" >/dev/null 2>&1 && (\"$1\" --version 2>&1 | head -n 1 || echo installed)",
                    "_",
                    &bin,
                ])
                .output(),
        )
        .await
        .map_err(|_| "沙箱容器内探测 CLI 超时".to_string())?
        .map_err(|e| format!("调用 docker exec 探测失败: {e}"))?;
        let available = out.status.success();
        let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok(json!({
            "ok": true,
            "harness_id": harness_id,
            "available": available,
            "binary": bin,
            "version": if available && !ver.is_empty() { Value::String(ver) } else { Value::Null },
            "location": format!("docker:{cname}"),
            "message": if available { "容器内 CLI 已就绪".to_string() } else { format!("容器 `{cname}` 内未找到 `{bin}`") },
        }));
    }

    let harness = engine
        .config()
        .harnesses
        .get(harness_id)
        .map_err(|e| format!("未注册的 Harness `{harness_id}`: {e}"))?;
    match harness.health_check().await {
        Ok(()) => {
            let ver = tokio::time::timeout(
                Duration::from_secs(5),
                tokio::process::Command::new(&bin).arg("--version").output(),
            )
            .await
            .ok()
            .and_then(|r| r.ok())
            .map(|o| {
                let txt = String::from_utf8_lossy(&o.stdout);
                let line = txt.lines().next().unwrap_or("").trim().to_string();
                if line.is_empty() {
                    String::from_utf8_lossy(&o.stderr)
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                } else {
                    line
                }
            })
            .filter(|s| !s.is_empty());
            Ok(json!({
                "ok": true,
                "harness_id": harness_id,
                "available": true,
                "binary": bin,
                "version": ver,
                "location": "worker_host",
                "message": "执行节点 CLI 已就绪",
            }))
        }
        Err(err) => Ok(json!({
            "ok": true,
            "harness_id": harness_id,
            "available": false,
            "binary": bin,
            "version": Value::Null,
            "location": "worker_host",
            "message": err.to_string(),
        })),
    }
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

    let mut spec = sbx_row
        .as_ref()
        .and_then(|r| serde_json::from_value::<SandboxSpec>(r.spec_json.clone()).ok())
        .unwrap_or_default();
    if let Some(ref row) = sbx_row {
        if row.driver == "docker"
            && matches!(row.status.as_str(), "stopped" | "destroyed" | "paused")
        {
            // Docker 沙箱非运行态时 fail-closed，严禁静默清空 container_name 回退宿主机执行。
            return Err(format!(
                "Docker 沙箱当前处于 `{}` 状态，已拒绝回退宿主机操作",
                row.status
            ));
        }
        // 修复原因：spec_json.driver 仍保留声明值（如 auto），须以实际解析落库的 row.driver 重建 ActiveSandbox。
        if !row.driver.trim().is_empty() && row.driver != "auto" {
            spec.driver = row.driver.clone();
        }
    }
    let mut active = ActiveSandbox::from_spec(&spec, &ws_dir);
    if let Some(ref row) = sbx_row {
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
    let mut spec: SandboxSpec = serde_json::from_value(row.spec_json.clone()).unwrap_or_default();
    if row.driver == "docker" && matches!(row.status.as_str(), "stopped" | "destroyed" | "paused") {
        return Err(format!(
            "Docker 沙箱当前处于 `{}` 状态，已拒绝回退宿主机操作",
            row.status
        ));
    }
    if !row.driver.trim().is_empty() && row.driver != "auto" {
        spec.driver = row.driver.clone();
    }
    let mut active = ActiveSandbox::from_spec(&spec, &ws);
    active.container_name = row.container_name;
    Ok((ws, active))
}
