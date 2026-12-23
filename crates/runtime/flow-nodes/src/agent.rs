#![deny(warnings)]
//! AI Agent 节点执行器：衔接角色资产、Harness、验证门禁与内部自纠错循环。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
#[cfg(test)]
use chrono::Utc;
use flow_domain::render_str_strict;
use flow_harness::{HarnessInvocation, MemoryGateSink};
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateDecision, GateFinding, GateResult, McpServerSpec, NodeKind,
    NodeSpec, RuleSpec, SkillSpec, TokenUsage,
};

use crate::shell::run_sandboxed_shell_in;
use crate::{
    NodeError, NodeExecutor, NodeOutput, NodeRunContext, read_route_file, resolve_timeout,
};

/// AI Agent 协作节点执行器。
pub struct AgentNodeExecutor;

async fn run_verification_gates(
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

#[async_trait]
impl NodeExecutor for AgentNodeExecutor {
    fn kind(&self) -> &'static str {
        "agent"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let NodeKind::Agent {
            role_ref,
            harness,
            model,
            effort,
            node_prompt,
            verification,
            self_loop,
        } = &node.kind
        else {
            return Err(NodeError::InvalidConfig(format!(
                "节点 {} 不是 Agent 节点",
                node.id
            )));
        };

        let role = role_ref
            .as_ref()
            .and_then(|key| ctx.snapshot.roles.get(key))
            .cloned();

        if let Some(key) = role_ref
            && role.is_none()
        {
            return Err(NodeError::InvalidConfig(format!(
                "Agent 节点 {} 引用的角色 `{key}` 未在工作流快照中冻结",
                node.id
            )));
        }

        let harness_id = harness
            .clone()
            .or_else(|| role.as_ref().and_then(|r| r.default_harness.clone()))
            .or_else(|| {
                ctx.rendered_config
                    .get("harness")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "zhuye".to_string());

        let harness_impl = ctx
            .harnesses
            .get(&harness_id)
            .map_err(|e| NodeError::Execution(e.to_string()))?;

        let resolved_model = model
            .clone()
            .or_else(|| role.as_ref().and_then(|r| r.default_model.clone()))
            .or_else(|| {
                ctx.rendered_config
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            });

        let resolved_effort = effort
            .clone()
            .or_else(|| role.as_ref().and_then(|r| r.default_effort.clone()));

        let readonly = ctx
            .rendered_config
            .get("readonly")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| role.as_ref().is_some_and(|r| r.readonly));

        let mut base_prompt = ctx
            .rendered_config
            .get("prompt")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| node_prompt.clone())
            .unwrap_or_else(|| node.title.clone());

        base_prompt = render_str_strict(&base_prompt, &ctx.workflow_vars)
            .map_err(|e| NodeError::InvalidConfig(format!("Agent 提示词模板渲染失败: {e}")))?;

        let mut skills: Vec<SkillSpec> = Vec::new();
        let mut mcp_servers: Vec<McpServerSpec> = Vec::new();
        let mut rules: Vec<RuleSpec> = Vec::new();
        if let Some(r) = &role {
            for sk in &r.skills {
                if let Some(spec) = ctx.snapshot.skills.get(sk) {
                    skills.push(spec.clone());
                }
            }
            for mk in &r.mcp_servers {
                if let Some(spec) = ctx.snapshot.mcp_servers.get(mk) {
                    mcp_servers.push(spec.clone());
                }
            }
            for rk in &r.rules {
                if let Some(spec) = ctx.snapshot.rules.get(rk) {
                    rules.push(spec.clone());
                } else {
                    rules.push(RuleSpec {
                        key: rk.clone(),
                        name: rk.clone(),
                        content: rk.clone(),
                        ..Default::default()
                    });
                }
            }
        }

        let max_self_loops = match self_loop {
            Some(sl) if sl.enabled => sl.max_iterations.max(1),
            _ => 1,
        };
        let timeout = resolve_timeout(node, 600);
        let mut total_usage = TokenUsage::default();
        let mut current_prompt = base_prompt.clone();
        let mut last_output = String::new();
        let mut last_gate: Option<GateResult> = None;
        let mut last_verify_log = String::new();

        for iter in 1..=max_self_loops {
            let sink = Arc::new(MemoryGateSink::new());
            let iter_scratch = ctx.scratch_dir.join(format!("iter_{iter}"));
            tokio::fs::create_dir_all(&iter_scratch).await?;
            let route_file = iter_scratch.join("route.txt");
            let mut env = ctx.env.clone();
            let route_env_val = if ctx.sandbox.uses_docker() {
                flow_harness::sandbox_agent_exec::map_host_to_container_path(
                    &route_file,
                    &ctx.workspace_dir,
                )
            } else {
                route_file.to_string_lossy().into_owned()
            };
            env.insert("ZHUYE_FLOW_ROUTE_FILE".to_string(), route_env_val);

            if iter == 1 {
                let receipt = flow_protocol::NodeContextReceipt {
                    harness: Some(harness_id.clone()),
                    model: resolved_model.clone(),
                    role_ref: role_ref.clone(),
                    rule_keys: rules.iter().map(|r| r.key.clone()).collect(),
                    skill_keys: skills.iter().map(|s| s.key.clone()).collect(),
                    mcp_keys: mcp_servers.iter().map(|m| m.key.clone()).collect(),
                    sandbox_driver: Some(ctx.sandbox.driver.as_str().to_string()),
                    sandbox_image: ctx.sandbox.image.clone(),
                    sandbox_image_digest: None,
                    network_mode: Some(if ctx.sandbox.allowed_domains.is_empty() {
                        "none".to_string()
                    } else {
                        "allowlist".to_string()
                    }),
                    injected_env_keys: env.keys().cloned().collect(),
                    injected_secret_names: Vec::new(),
                    repo_instructions_file: None,
                    repo_instructions_sha256: None,
                    spec_hash: None,
                };
                let mut r_ev = FlowEvent::new(
                    ctx.run_id,
                    Some(node.id.clone()),
                    FlowEventCategory::Lifecycle,
                    "agent.context_receipt",
                    serde_json::to_value(&receipt).unwrap_or(serde_json::Value::Null),
                );
                r_ev.attempt = Some(ctx.attempt);
                let _ = ctx.event_tx.send(r_ev).await;
            }

            let inv = HarnessInvocation {
                run_id: ctx.run_id,
                node_id: node.id.clone(),
                prompt: current_prompt.clone(),
                workspace_dir: ctx.workspace_dir.clone(),
                scratch_dir: iter_scratch,
                model: resolved_model.clone(),
                effort: resolved_effort.clone(),
                role: role.clone(),
                readonly,
                skills: skills.clone(),
                mcp_servers: mcp_servers.clone(),
                rules: rules.clone(),
                docker_container: ctx.sandbox.container_name.clone(),
                workflow_vars: ctx.workflow_vars.clone(),
                env,
                gate_sink: sink.clone(),
                event_tx: ctx.event_tx.clone(),
                cancel: ctx.cancel.clone(),
            };

            let outcome = tokio::select! {
                _ = ctx.cancel.cancelled() => return Err(NodeError::Cancelled),
                res = tokio::time::timeout(timeout, harness_impl.execute(inv)) => match res {
                    Ok(Ok(out)) => out,
                    Ok(Err(flow_harness::HarnessError::Cancelled)) => return Err(NodeError::Cancelled),
                    Ok(Err(e)) => return Err(NodeError::Execution(e.to_string())),
                    Err(_) => return Err(NodeError::Timeout(timeout.as_secs())),
                }
            };

            // 为本轮用量标注执行器与模型归属，供成本核算按费率卡匹配。
            let mut iter_usage = outcome.usage;
            iter_usage.provider = harness_id.clone();
            iter_usage.model = resolved_model.clone().unwrap_or_default();
            total_usage.add_assign(&iter_usage);
            last_output = outcome.final_output;
            let mut gate = sink.take();
            if gate.is_none() {
                let file_routes = read_route_file(&route_file).await;
                if !file_routes.is_empty() {
                    gate = Some(GateResult {
                        decision: GateDecision::Pass,
                        reason: "通过旁路路由文件推进".to_string(),
                        summary: Some(last_output.clone()),
                        route: file_routes,
                        ..Default::default()
                    });
                }
            }

            if verification.is_empty() {
                last_gate = Some(gate.unwrap_or_else(|| GateResult {
                    decision: GateDecision::Pass,
                    reason: "Agent 节点执行完成".to_string(),
                    summary: Some(last_output.clone()),
                    ..Default::default()
                }));
                break;
            }

            let (verify_ok, findings, verify_log) =
                run_verification_gates(node, verification, &ctx, timeout).await?;
            last_verify_log = verify_log;

            if verify_ok {
                last_gate = Some(gate.unwrap_or_else(|| GateResult {
                    decision: GateDecision::Pass,
                    reason: "Agent 与全部验证门禁均已通过".to_string(),
                    summary: Some(last_output.clone()),
                    ..Default::default()
                }));
                break;
            }

            if iter < max_self_loops {
                let feedback = findings
                    .iter()
                    .map(|f| {
                        format!(
                            "- {}: {}",
                            f.title,
                            f.evidence.as_deref().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                current_prompt = format!(
                    "{base_prompt}\n\n# 确定性验证门禁未通过（第 {iter}/{max_self_loops} 轮内部自纠错）\n请修复以下问题后继续校验：\n{feedback}"
                );
                continue;
            }

            let exhausted_decision = match self_loop.as_ref().map(|s| s.on_exhausted.as_str()) {
                Some("human") => GateDecision::Human,
                _ => GateDecision::Fail,
            };
            last_gate = Some(GateResult {
                decision: exhausted_decision,
                reason: format!("验证门禁在 {max_self_loops} 轮内部修复后仍未通过"),
                action_required: if exhausted_decision == GateDecision::Human {
                    Some("请人工核查验证门禁失败原因".to_string())
                } else {
                    None
                },
                summary: Some(last_output.clone()),
                findings,
                route: gate.map(|g| g.route).unwrap_or_default(),
                ..Default::default()
            });
        }

        let mut outputs = BTreeMap::new();
        outputs.insert("final_output".to_string(), serde_json::json!(last_output));
        outputs.insert("harness".to_string(), serde_json::json!(harness_id));
        if !last_verify_log.is_empty() {
            outputs.insert(
                "verification_log".to_string(),
                serde_json::json!(last_verify_log),
            );
        }

        Ok(NodeOutput {
            outputs,
            gate_result: last_gate,
            usage: total_usage,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flow_harness::HarnessRegistry;
    use flow_protocol::{AgentSelfLoopPolicy, VerificationGate, WorkflowIr, WorkflowSnapshot};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;

    #[tokio::test]
    async fn agent_self_loop_retries_verification_until_exhausted() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ok.flag");
        let (tx, _rx) = mpsc::channel(32);

        let node = NodeSpec {
            id: "coder".to_string(),
            title: "编码实现".to_string(),
            kind: NodeKind::Agent {
                role_ref: None,
                harness: Some("mock".to_string()),
                model: Some("mock".to_string()),
                effort: None,
                node_prompt: Some("实现功能 [[mock:output=attempted]]".to_string()),
                verification: vec![VerificationGate {
                    name: "flag-check".to_string(),
                    commands: vec![format!("test -f {}", marker.display())],
                    required: true,
                }],
                self_loop: Some(AgentSelfLoopPolicy {
                    enabled: true,
                    max_iterations: 2,
                    on_exhausted: "human".to_string(),
                }),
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

        let ctx = NodeRunContext {
            run_id: uuid::Uuid::new_v4(),
            attempt: 1,
            rendered_config: serde_json::json!({}),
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
                    sandbox: Default::default(),
                    nodes: vec![node.clone()],
                    edges: vec![],
                    finally_nodes: vec![],
                    manager: None,
                },
                roles: BTreeMap::new(),
                skills: BTreeMap::new(),
                mcp_servers: BTreeMap::new(),
                rules: BTreeMap::new(),
                frozen_at: Utc::now(),
            },
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join(".scratch"),
            sandbox: crate::ActiveSandbox::from_spec(&Default::default(), dir.path()),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };

        let out = AgentNodeExecutor.execute(&node, ctx).await.unwrap();
        let gate = out.gate_result.unwrap();
        assert_eq!(gate.decision, GateDecision::Human);
        assert_eq!(gate.findings.len(), 1);
        assert_eq!(out.usage.input_tokens, 2);
    }
}
