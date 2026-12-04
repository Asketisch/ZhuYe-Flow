#![deny(warnings)]
//! 外部 Agent CLI Harness（Claude Code / Codex / Cursor / OpenCode）。
//!
//! 为每次节点调用分配独立沙箱 `HOME` 并物化 `flow-gate-mcp` 本地桥接配置，
//! 将子进程 `stream-json` 输出归一化为标准 [`FlowEvent`] 流并回收 `GateResult`。

pub mod providers;
pub mod sandbox;

use std::process::Stdio;

use async_trait::async_trait;
use flow_protocol::{GateDecision, GateResult, TokenUsage};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use zhuye_sanitize::redact_string;

pub use providers::ExternalProvider;

use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

/// 通用外部 CLI Agent 适配器。
#[derive(Debug, Clone)]
pub struct ExternalCliHarness {
    provider: ExternalProvider,
}

impl ExternalCliHarness {
    /// 构造指定提供方的外部 CLI 适配器。
    pub fn new(provider: ExternalProvider) -> Self {
        Self { provider }
    }
}

#[async_trait]
impl AgentHarness for ExternalCliHarness {
    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            id: self.provider.id().to_string(),
            display_name: self.provider.display_name().to_string(),
            in_process: false,
            supports_streaming: true,
            supports_mcp: true,
            supports_hooks: false,
        }
    }

    async fn health_check(&self) -> Result<(), HarnessError> {
        let bin = self.provider.default_binary();
        let path_obj = std::path::Path::new(&bin);
        if path_obj.is_absolute() && path_obj.exists() {
            return Ok(());
        }
        let found = Command::new("which")
            .arg(&bin)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .is_ok_and(|s| s.success());
        if found {
            Ok(())
        } else {
            Err(HarnessError::NotFound(format!(
                "外部 CLI `{bin}` 未在 PATH 中找到"
            )))
        }
    }

    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }

        let isolated_home = inv.scratch_dir.join("isolated_home");
        let gate_file = inv.scratch_dir.join("gate_result.json");
        let vars_file = inv.scratch_dir.join("workflow_vars.json");
        let route_file = inv.scratch_dir.join("route.txt");
        tokio::fs::create_dir_all(&isolated_home).await?;
        tokio::fs::create_dir_all(&inv.workspace_dir).await?;

        let vars_bytes = serde_json::to_vec_pretty(&inv.workflow_vars).unwrap_or_default();
        tokio::fs::write(&vars_file, vars_bytes).await?;

        let effective_ro = inv.readonly || inv.role.as_ref().is_some_and(|r| r.readonly);
        let gate_mcp_bin = sandbox::resolve_gate_mcp_bin();
        let args = providers::prepare_provider_invocation(
            self.provider,
            &isolated_home,
            &gate_mcp_bin,
            &gate_file,
            &vars_file,
            &inv.prompt,
            inv.model.as_deref(),
            effective_ro,
        )?;
        let scrubbed_env =
            sandbox::build_scrubbed_env(&isolated_home, &inv.env, &gate_file, &route_file)?;

        let bin = self.provider.default_binary();
        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .current_dir(&inv.workspace_dir)
            .env_clear()
            .envs(&scrubbed_env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| HarnessError::Init(format!("启动外部 CLI `{bin}` 失败: {e}")))?;

        let stdout = child.stdout.take().expect("stdout piped");
        let mut reader = BufReader::new(stdout).lines();
        let mut final_output = String::new();
        let mut usage = TokenUsage::default();

        loop {
            tokio::select! {
                _ = inv.cancel.cancelled() => {
                    let _ = child.kill().await;
                    return Err(HarnessError::Cancelled);
                }
                line_res = reader.next_line() => {
                    match line_res? {
                        Some(line) => {
                            let clean = redact_string(&line);
                            let (ev, maybe_text, maybe_usage) = providers::normalize_external_line(
                                self.provider,
                                inv.run_id,
                                &inv.node_id,
                                &clean,
                            );
                            if let Some(t) = maybe_text {
                                if !final_output.is_empty() {
                                    final_output.push('\n');
                                }
                                final_output.push_str(&t);
                            }
                            if let Some(u) = maybe_usage {
                                usage.add_assign(&u);
                            }
                            let _ = inv.event_tx.send(ev).await;
                        }
                        None => break,
                    }
                }
            }
        }

        let status = child.wait().await?;
        let stderr_bytes = if let Some(mut err_pipe) = child.stderr.take() {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut err_pipe, &mut buf).await;
            redact_string(&String::from_utf8_lossy(&buf))
        } else {
            String::new()
        };

        if !status.success() {
            return Err(HarnessError::Execution(format!(
                "外部 CLI `{bin}` 非零退出（code={:?}）: {}",
                status.code(),
                stderr_bytes.trim()
            )));
        }

        if let Ok(raw_gate) = tokio::fs::read_to_string(&gate_file).await
            && let Ok(gate) = serde_json::from_str::<GateResult>(&raw_gate)
        {
            inv.gate_sink.submit(gate).await?;
        } else if let Ok(raw_route) = tokio::fs::read_to_string(&route_file).await {
            let route: Vec<String> = raw_route
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            inv.gate_sink
                .submit(GateResult {
                    decision: GateDecision::Pass,
                    reason: format!("{} 完成", self.provider.display_name()),
                    action_required: None,
                    summary: Some(final_output.clone()),
                    findings: vec![],
                    route,
                })
                .await?;
        }

        Ok(HarnessOutcome {
            final_output: redact_string(&final_output),
            usage,
        })
    }
}
