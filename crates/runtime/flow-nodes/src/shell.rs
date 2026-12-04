#![deny(warnings)]
//! Shell 命令执行器（集成 `zhuye-sandbox::OsSandbox` 与 `$ZHUYE_FLOW_ROUTE_FILE`）。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateDecision, GateResult, NodeSpec, SandboxSpec,
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use zhuye_sandbox::{OsSandbox, OsSandboxStatus};
use zhuye_sanitize::redact_string;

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
}

/// 在给定沙箱策略与超时控制下运行一条 Shell 命令，并对输出做密钥脱敏。
#[allow(clippy::too_many_arguments)]
pub async fn run_sandboxed_shell(
    command: &str,
    workspace_dir: &Path,
    scratch_dir: &Path,
    sandbox_spec: &SandboxSpec,
    extra_env: &BTreeMap<String, String>,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<ShellCmdOutcome, NodeError> {
    if cancel.is_cancelled() {
        return Err(NodeError::Cancelled);
    }

    tokio::fs::create_dir_all(workspace_dir).await?;
    tokio::fs::create_dir_all(scratch_dir).await?;
    let route_file = scratch_dir.join(format!("route-{}.txt", uuid::Uuid::new_v4()));

    let cfg_os_level = match sandbox_spec.driver.trim() {
        "passthrough" => Some(false),
        _ => Some(true),
    };
    let allow_network = !sandbox_spec.allowed_domains.is_empty();
    let sandbox = OsSandbox::resolve(
        cfg_os_level,
        vec![workspace_dir.to_path_buf(), scratch_dir.to_path_buf()],
        allow_network,
    );
    sandbox
        .enforce_or_fail()
        .map_err(|e| NodeError::Execution(format!("OS 沙箱初始化失败: {e}")))?;

    let mut seatbelt_profile_path = None;
    let mut cmd = match sandbox.status() {
        OsSandboxStatus::Seatbelt => {
            let (bin, args) = sandbox
                .seatbelt_argv(workspace_dir, command)
                .map_err(|e| NodeError::Execution(format!("生成 Seatbelt 策略失败: {e}")))?;
            if args.len() >= 2 && args[0] == "-f" {
                seatbelt_profile_path = Some(std::path::PathBuf::from(&args[1]));
            }
            let mut c = Command::new(bin);
            c.args(args);
            c
        }
        #[cfg(target_os = "linux")]
        OsSandboxStatus::Landlock => {
            let mut c = Command::new("sh");
            c.args(["-c", command]);
            let hook = sandbox.landlock_pre_exec(workspace_dir.to_path_buf());
            unsafe {
                c.pre_exec(hook);
            }
            c
        }
        _ => {
            let mut c = Command::new("sh");
            c.args(["-c", command]);
            c
        }
    };

    cmd.current_dir(workspace_dir)
        .env("ZHUYE_FLOW_ROUTE_FILE", &route_file)
        .envs(extra_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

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

    let route = read_route_file(&route_file).await;
    cleanup_temp(Some(&route_file)).await;

    Ok(ShellCmdOutcome {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: redact_string(&String::from_utf8_lossy(&output.stdout)),
        stderr: redact_string(&String::from_utf8_lossy(&output.stderr)),
        route,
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
        let mut last_exit = 0i32;

        for cmd_str in &commands {
            let outcome = run_sandboxed_shell(
                cmd_str,
                &ctx.workspace_dir,
                &ctx.scratch_dir,
                &ctx.snapshot.workflow.sandbox,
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

            let _ = ctx
                .event_tx
                .send(FlowEvent {
                    seq: 0,
                    run_id: ctx.run_id,
                    node_id: Some(node.id.clone()),
                    category: FlowEventCategory::Log,
                    event_type: "shell.command_finished".to_string(),
                    payload: serde_json::json!({
                        "command": redact_string(cmd_str),
                        "exit_code": last_exit,
                        "stdout": outcome.stdout,
                        "stderr": outcome.stderr,
                    }),
                    timestamp: Utc::now(),
                })
                .await;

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

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: format!("shell 执行完成（exit_code={last_exit}）"),
                action_required: None,
                summary: Some(combined_stdout),
                findings: vec![],
                route: all_routes,
            }),
            usage: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flow_harness::HarnessRegistry;
    use flow_protocol::{NodeKind, WorkflowIr, WorkflowSnapshot};
    use tokio::sync::mpsc;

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
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                frozen_at: Utc::now(),
            },
            workspace_dir: ws.to_path_buf(),
            scratch_dir: ws.join(".scratch"),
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
}
