#![deny(warnings)]
//! Shell 命令执行器（集成常驻/即用即销毁沙箱与 `$ZHUYE_FLOW_ROUTE_FILE`）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
#[cfg(test)]
use chrono::Utc;
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec, SandboxSpec,
};
use zhuye_sanitize::redact_string;

use crate::sandbox::ActiveSandbox;
use crate::{
    NodeError, NodeExecutor, NodeOutput, NodeRunContext, read_route_file, resolve_timeout,
};

/// Shell 命令节点执行器（`executor = "shell"`）。
pub struct ShellExecutor;

/// 单条命令执行返回摘要。
#[derive(Debug, Clone)]
pub struct ShellCmdOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub route: Vec<String>,
    pub gate_result: Option<GateResult>,
}

fn prepare_sidecar_paths(
    workspace_dir: &Path,
    scratch_dir: &Path,
    uses_docker: bool,
    prefix: &str,
    ext: &str,
) -> (PathBuf, String) {
    let fname = format!("{prefix}-{}.{ext}", uuid::Uuid::new_v4());
    if uses_docker {
        let host_dir = workspace_dir.join(".zhuye_flow_scratch");
        let host_path = host_dir.join(&fname);
        let container_path = format!("/workspace/.zhuye_flow_scratch/{fname}");
        (host_path, container_path)
    } else {
        let host_path = scratch_dir.join(&fname);
        let env_str = host_path.to_string_lossy().into_owned();
        (host_path, env_str)
    }
}

async fn read_gate_file(path: &Path) -> Option<GateResult> {
    let raw = tokio::fs::read_to_string(path).await.ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<GateResult>(trimmed).ok()
}

/// 兼容旧签名：按 [`SandboxSpec`] 在当前工作区执行沙箱 Shell 命令。
#[allow(clippy::too_many_arguments)]
pub async fn run_sandboxed_shell(
    command: &str,
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox_spec: &SandboxSpec,
    extra_env: &BTreeMap<String, String>,
    timeout: Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<ShellCmdOutcome, NodeError> {
    let sandbox = ActiveSandbox::from_spec(sandbox_spec, workspace_dir);
    run_sandboxed_shell_in(
        command,
        workspace_dir,
        scratch_dir,
        &sandbox,
        extra_env,
        timeout,
        cancel,
    )
    .await
}

/// 在已解析的 [`ActiveSandbox`] 与超时控制下运行一条 Shell 命令，并对输出做密钥脱敏。
#[allow(clippy::too_many_arguments)]
pub async fn run_sandboxed_shell_in(
    command: &str,
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox: &ActiveSandbox,
    extra_env: &BTreeMap<String, String>,
    timeout: Duration,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<ShellCmdOutcome, NodeError> {
    if cancel.is_cancelled() {
        return Err(NodeError::Cancelled);
    }

    tokio::fs::create_dir_all(workspace_dir).await?;
    tokio::fs::create_dir_all(scratch_dir).await?;

    let (route_host_path, route_env_val) = prepare_sidecar_paths(
        workspace_dir,
        scratch_dir,
        sandbox.uses_docker(),
        "route",
        "txt",
    );
    let (gate_host_path, gate_env_val) = prepare_sidecar_paths(
        workspace_dir,
        scratch_dir,
        sandbox.uses_docker(),
        "gate",
        "json",
    );
    if let Some(parent) = route_host_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let mut env_with_gate = extra_env.clone();
    env_with_gate.insert("ZHUYE_FLOW_GATE_FILE".to_string(), gate_env_val);

    let (mut cmd, seatbelt_profile_path) = sandbox.build_exec_command(
        command,
        workspace_dir,
        scratch_dir,
        &env_with_gate,
        &route_env_val,
    )?;

    cmd.kill_on_drop(true);
    let child = cmd.spawn()?;
    let wait_res = tokio::select! {
        _ = cancel.cancelled() => {
            cleanup_temp(seatbelt_profile_path.as_deref()).await;
            return Err(NodeError::Cancelled);
        }
        res = tokio::time::timeout(timeout, child.wait_with_output()) => res,
    };

    cleanup_temp(seatbelt_profile_path.as_deref()).await;

    let output = match wait_res {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(NodeError::Io(e)),
        Err(_) => return Err(NodeError::Timeout(timeout.as_secs())),
    };

    let route = read_route_file(&route_host_path).await;
    let gate_result = read_gate_file(&gate_host_path).await;
    cleanup_temp(Some(&route_host_path)).await;
    cleanup_temp(Some(&gate_host_path)).await;

    Ok(ShellCmdOutcome {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: redact_string(&String::from_utf8_lossy(&output.stdout)),
        stderr: redact_string(&String::from_utf8_lossy(&output.stderr)),
        route,
        gate_result,
    })
}

async fn cleanup_temp(path: Option<&Path>) {
    if let Some(p) = path {
        let _ = tokio::fs::remove_file(p).await;
    }
}

#[async_trait]
impl NodeExecutor for ShellExecutor {
    fn kind(&self) -> &'static str {
        "shell"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let commands: Vec<String> = if let Some(cmd) =
            ctx.rendered_config.get("command").and_then(|v| v.as_str())
        {
            vec![cmd.to_string()]
        } else if let Some(script) = ctx.rendered_config.get("script").and_then(|v| v.as_str()) {
            vec![script.to_string()]
        } else if let Some(arr) = ctx
            .rendered_config
            .get("commands")
            .and_then(|v| v.as_array())
        {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        } else {
            return Err(NodeError::InvalidConfig(format!(
                "shell 节点 {} 缺少 config.command 或 config.commands",
                node.id
            )));
        };

        if commands.is_empty() {
            return Err(NodeError::InvalidConfig(
                "shell 命令列表不能为空".to_string(),
            ));
        }

        let allow_nonzero = ctx
            .rendered_config
            .get("allow_nonzero")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let timeout = resolve_timeout(node, 300);
        let mut combined_stdout = String::new();
        let mut combined_stderr = String::new();
        let mut all_routes = Vec::new();
        let mut explicit_gate: Option<GateResult> = None;
        let mut last_exit = 0i32;

        for cmd_str in &commands {
            let outcome = run_sandboxed_shell_in(
                cmd_str,
                &ctx.workspace_dir,
                &ctx.scratch_dir,
                &ctx.sandbox,
                &ctx.env,
                timeout,
                &ctx.cancel,
            )
            .await?;

            if !outcome.stdout.is_empty() {
                if !combined_stdout.is_empty() {
                    combined_stdout.push('\n');
                }
                combined_stdout.push_str(&outcome.stdout);
            }
            if !outcome.stderr.is_empty() {
                if !combined_stderr.is_empty() {
                    combined_stderr.push('\n');
                }
                combined_stderr.push_str(&outcome.stderr);
            }
            for r in outcome.route {
                if !all_routes.contains(&r) {
                    all_routes.push(r);
                }
            }
            last_exit = outcome.exit_code;
            let (out_preview, out_trunc) = flow_domain::truncate_preview_utf8(
                &outcome.stdout,
                flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
            );
            let (err_preview, err_trunc) = flow_domain::truncate_preview_utf8(
                &outcome.stderr,
                flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
            );
            let mut ev = FlowEvent::new(
                ctx.run_id,
                Some(node.id.clone()),
                FlowEventCategory::Log,
                "shell.command_finished",
                serde_json::json!({
                    "command": redact_string(cmd_str),
                    "exit_code": last_exit,
                    "sandbox_mode": ctx.sandbox.mode.as_str(),
                    "sandbox_driver": ctx.sandbox.driver.as_str(),
                    "stdout": out_preview,
                    "stderr": err_preview,
                }),
            );
            ev.attempt = Some(ctx.attempt);
            ev.truncated = out_trunc || err_trunc;
            let _ = ctx.event_tx.send(ev).await;

            if let Some(g) = outcome.gate_result {
                for r in &g.route {
                    if !all_routes.contains(r) {
                        all_routes.push(r.clone());
                    }
                }
                let stop_early = matches!(
                    g.decision,
                    GateDecision::Human | GateDecision::Rework | GateDecision::Fail
                );
                explicit_gate = Some(g);
                if stop_early {
                    break;
                }
                continue;
            }

            if last_exit != 0 && !allow_nonzero {
                return Err(NodeError::Execution(format!(
                    "命令 `{}` 退出码为 {last_exit}: {}",
                    redact_string(cmd_str),
                    outcome.stderr.trim()
                )));
            }
        }

        let mut outputs = BTreeMap::new();
        outputs.insert("exit_code".to_string(), serde_json::json!(last_exit));
        outputs.insert(
            "stdout".to_string(),
            serde_json::json!(combined_stdout.clone()),
        );
        outputs.insert("stderr".to_string(), serde_json::json!(combined_stderr));
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(combined_stdout.trim()) {
            outputs.insert("json".to_string(), parsed);
        }

        let gate = if let Some(mut g) = explicit_gate {
            for r in all_routes {
                if !g.route.contains(&r) {
                    g.route.push(r);
                }
            }
            if g.summary.is_none() && !combined_stdout.is_empty() {
                g.summary = Some(combined_stdout);
            }
            g
        } else {
            GateResult {
                decision: GateDecision::Pass,
                reason: format!("shell 执行完成（exit_code={last_exit}）"),
                action_required: None,
                summary: Some(combined_stdout),
                jump_to: None,
                findings: vec![],
                route: all_routes,
                input_schema: vec![],
            }
        };

        Ok(NodeOutput {
            outputs,
            gate_result: Some(gate),
            usage: Default::default(),
            capability_request: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flow_harness::HarnessRegistry;
    use flow_protocol::{NodeKind, WorkflowIr, WorkflowSnapshot};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;

    fn test_ctx(ws: &Path, cfg: serde_json::Value) -> NodeRunContext {
        let (tx, _rx) = mpsc::channel(16);
        NodeRunContext {
            run_id: uuid::Uuid::new_v4(),
            attempt: 1,
            rendered_config: cfg,
            workflow_vars: BTreeMap::new(),
            env: BTreeMap::new(),
            snapshot: WorkflowSnapshot {
                workflow: WorkflowIr {
                    schema_version: "v1".to_string(),
                    key: "test".to_string(),
                    name: "test".to_string(),
                    description: String::new(),
                    extends: None,
                    metadata: Default::default(),
                    requirements: vec![],
                    defaults: BTreeMap::new(),
                    sandbox: SandboxSpec::default(),
                    nodes: vec![],
                    edges: vec![],
                    finally_nodes: vec![],
                    manager: None,
                    capability_policy: None,
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                rules: BTreeMap::new(),
                toolhub_tools: BTreeMap::new(),
                frozen_at: Utc::now(),
            },
            workspace_dir: ws.to_path_buf(),
            scratch_dir: ws.join(".scratch"),
            artifact_root_dir: None,
            sandbox: ActiveSandbox::from_spec(
                &SandboxSpec {
                    driver: "passthrough".to_string(),
                    ..Default::default()
                },
                ws,
            ),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        }
    }

    #[tokio::test]
    async fn shell_executes_command_and_reads_route_file() {
        let dir = tempfile::tempdir().unwrap();
        let node = NodeSpec {
            id: "sh1".to_string(),
            title: "Shell".to_string(),
            kind: NodeKind::Task {
                executor: "shell".to_string(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        };
        let ctx = test_ctx(
            dir.path(),
            serde_json::json!({
                "command": "echo 'branch_a' >> \"$ZHUYE_FLOW_ROUTE_FILE\" && echo hello-world"
            }),
        );
        let out = ShellExecutor.execute(&node, ctx).await.unwrap();
        assert_eq!(out.outputs.get("exit_code").unwrap(), &serde_json::json!(0));
        assert!(
            out.outputs
                .get("stdout")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("hello-world")
        );
        assert_eq!(out.gate_result.unwrap().route, vec!["branch_a".to_string()]);
    }

    #[tokio::test]
    async fn shell_reads_gate_file_for_human_input_or_rework() {
        let dir = tempfile::tempdir().unwrap();
        let node = NodeSpec {
            id: "sh_gate".to_string(),
            title: "ShellGate".to_string(),
            kind: NodeKind::Task {
                executor: "shell".to_string(),
            },
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        };
        let ctx = test_ctx(
            dir.path(),
            serde_json::json!({
                "command": "printf '%s' '{\"decision\":\"rework\",\"jump_to\":\"build\",\"reason\":\"校验失败\"}' > \"$ZHUYE_FLOW_GATE_FILE\""
            }),
        );
        let out = ShellExecutor.execute(&node, ctx).await.unwrap();
        let gate = out.gate_result.unwrap();
        assert_eq!(gate.decision, GateDecision::Rework);
        assert_eq!(gate.jump_to.as_deref(), Some("build"));
    }
}
