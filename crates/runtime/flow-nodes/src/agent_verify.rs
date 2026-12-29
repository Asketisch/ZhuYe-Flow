#![deny(warnings)]
//! Agent 节点确定性验证门禁执行辅助（从 `agent.rs` 拆分以维持 ≤500 行上限）。

use std::time::Duration;

use flow_domain::render_str_strict;
use flow_protocol::{FlowEvent, FlowEventCategory, GateFinding, NodeSpec};

use crate::shell::run_sandboxed_shell_in;
use crate::{NodeError, NodeRunContext};

/// 在节点沙箱内顺序执行确定性验证门禁命令，返回 `(是否全部通过, 问题清单, 汇总日志)`。
pub(crate) async fn run_verification_gates(
    node: &NodeSpec,
    gates: &[flow_protocol::VerificationGate],
    ctx: &NodeRunContext,
    timeout: Duration,
) -> Result<(bool, Vec<GateFinding>, String), NodeError> {
    let mut findings = Vec::new();
    let mut all_ok = true;
    let mut log_buf = String::new();

    for gate in gates {
        for cmd in &gate.commands {
            let rendered_cmd = render_str_strict(cmd, &ctx.workflow_vars)
                .map_err(|e| NodeError::InvalidConfig(format!("验证门禁模板渲染失败: {e}")))?;

            let gate_started = std::time::Instant::now();
            let out = run_sandboxed_shell_in(
                &rendered_cmd,
                &ctx.workspace_dir,
                &ctx.scratch_dir,
                &ctx.sandbox,
                &ctx.env,
                timeout,
                &ctx.cancel,
            )
            .await?;

            let passed = out.exit_code == 0;
            let (out_prev, out_trunc) = flow_domain::truncate_preview_utf8(
                &out.stdout,
                flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
            );
            let (err_prev, err_trunc) = flow_domain::truncate_preview_utf8(
                &out.stderr,
                flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
            );
            let mut ev = FlowEvent::new(
                ctx.run_id,
                Some(node.id.clone()),
                FlowEventCategory::Control,
                "agent.verification_gate",
                serde_json::json!({
                    "gate": gate.name,
                    "command": rendered_cmd,
                    "exit_code": out.exit_code,
                    "passed": passed,
                    "duration_ms": gate_started.elapsed().as_millis() as u64,
                    "stdout": out_prev,
                    "stderr": err_prev,
                }),
            );
            ev.attempt = Some(ctx.attempt);
            ev.truncated = out_trunc || err_trunc;
            let _ = ctx.event_tx.send(ev).await;

            log_buf.push_str(&format!(
                "[gate:{} cmd:`{}` exit={}]\n{}\n{}\n",
                gate.name, rendered_cmd, out.exit_code, out.stdout, out.stderr
            ));

            if !passed && gate.required {
                all_ok = false;
                findings.push(GateFinding {
                    severity: Some("error".to_string()),
                    title: format!("验证门禁 `{}` 失败（exit={}）", gate.name, out.exit_code),
                    evidence: Some(format!("{}\n{}", out.stdout, out.stderr)),
                });
            }
        }
    }

    Ok((all_ok, findings, log_buf))
}
