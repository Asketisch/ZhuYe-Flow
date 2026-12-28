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
            toolhub_tools: node_toolhub_selectors,
            capability_policy: node_cap_policy,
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

        let pick = |s: Option<&str>| {
            s.map(str::trim)
                .filter(|v| !v.is_empty() && *v != "default")
                .map(ToString::to_string)
        };
        let resolved_model = pick(model.as_deref())
            .or_else(|| pick(role.as_ref().and_then(|r| r.default_model.as_deref())))
            .or_else(|| pick(ctx.rendered_config.get("model").and_then(|v| v.as_str())))
            .or_else(|| pick(ctx.env.get("ZHUYE_FLOW_DEFAULT_MODEL").map(String::as_str)));

        let resolved_effort = effort
            .clone()
            .or_else(|| role.as_ref().and_then(|r| r.default_effort.clone()));

        let readonly = ctx
            .rendered_config
            .get("readonly")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| role.as_ref().is_some_and(|r| r.readonly));

        // `rendered_config.prompt` 已由调度层单次严格渲染并拼接人工引导/返工反馈，
        // 严禁二次 Jinja 渲染以杜绝 SSTI 与正文含 `{{` 时误报错；仅在直接调用裸 `node_prompt` 时渲染一次。
        let base_prompt = if let Some(pre_rendered) =
            ctx.rendered_config.get("prompt").and_then(|v| v.as_str())
        {
            pre_rendered.to_string()
        } else if let Some(raw_prompt) = node_prompt.as_deref() {
            render_str_strict(raw_prompt, &ctx.workflow_vars)
                .map_err(|e| NodeError::InvalidConfig(format!("Agent 提示词模板渲染失败: {e}")))?
        } else {
            node.title.clone()
        };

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

        // 合并角色绑定、节点绑定与运行期热加载（`_dynamic_tools[node.id]`）的 ToolHub 工具集合。
        let dynamic_keys: Vec<String> = ctx
            .workflow_vars
            .get("_dynamic_tools")
            .and_then(|v| v.get(&node.id))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let bound_toolhub_tools = flow_domain::resolve_bound_toolhub_specs(
            &ctx.snapshot.toolhub_tools,
            role.as_ref(),
            node_toolhub_selectors,
            &dynamic_keys,
        );
        let toolhub_catalog: Vec<flow_protocol::ToolHubCatalogEntry> = ctx
            .snapshot
            .toolhub_tools
            .values()
            .map(flow_protocol::ToolHubCatalogEntry::from)
            .collect();
        let is_forge_run = ctx
            .workflow_vars
            .get(flow_domain::CAPABILITY_FORGE_GUARD_VAR)
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let eff_cap_policy =
            node_cap_policy
                .as_ref()
                .or(ctx.snapshot.workflow.capability_policy.as_ref());
        let allow_dynamic_tool_request = !is_forge_run
            && (eff_cap_policy.is_some_and(|p| p.enabled)
                || role.as_ref().is_some_and(|r| r.allow_dynamic_tool_request));

        let max_self_loops = match self_loop {
            Some(sl) if sl.enabled => sl.max_iterations.max(1),
            _ => 1,
        };
        let timeout = resolve_timeout(node, 600);
        let deadline = tokio::time::Instant::now() + timeout;
        let mut total_usage = TokenUsage::default();
        let mut current_prompt = base_prompt.clone();
        let mut last_output = String::new();
        let mut last_gate: Option<GateResult> = None;
        let mut last_cap_req: Option<flow_protocol::CapabilityRequestPayload> = None;
        let mut last_verify_log = String::new();
        let mut last_session_id: Option<String> = None;

        for iter in 1..=max_self_loops {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(NodeError::Timeout(timeout.as_secs()));
            }
            let sink = Arc::new(MemoryGateSink::new());
            let cap_sink = Arc::new(flow_harness::MemoryCapabilityRequestSink::new());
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

            let iter_cancel = ctx.cancel.child_token();
            let inv = HarnessInvocation {
                run_id: ctx.run_id,
                node_id: node.id.clone(),
                prompt: current_prompt.clone(),
                workspace_dir: ctx.workspace_dir.clone(),
                scratch_dir: iter_scratch,
                model: resolved_model.clone(),
                effort: resolved_effort.clone(),
                resume_session_id: last_session_id.clone(),
                extra_args: vec![],
                role: role.clone(),
                readonly,
                skills: skills.clone(),
                mcp_servers: mcp_servers.clone(),
                rules: rules.clone(),
                toolhub_tools: bound_toolhub_tools.clone(),
                toolhub_catalog: toolhub_catalog.clone(),
                allow_dynamic_tool_request,
                artifact_root_dir: ctx.artifact_root_dir.clone(),
                docker_container: ctx.sandbox.container_name.clone(),
                workflow_vars: ctx.workflow_vars.clone(),
                env,
                gate_sink: sink.clone(),
                capability_sink: Some(cap_sink.clone()),
                event_tx: ctx.event_tx.clone(),
                cancel: iter_cancel.clone(),
            };

            let outcome = tokio::select! {
                _ = ctx.cancel.cancelled() => {
                    iter_cancel.cancel();
                    return Err(NodeError::Cancelled);
                }
                res = tokio::time::timeout(remaining, harness_impl.execute(inv)) => match res {
                    Ok(Ok(out)) => out,
                    Ok(Err(flow_harness::HarnessError::Cancelled)) => return Err(NodeError::Cancelled),
                    Ok(Err(e)) => return Err(NodeError::Execution(e.to_string())),
                    Err(_) => {
                        iter_cancel.cancel();
                        return Err(NodeError::Timeout(timeout.as_secs()));
                    }
                }
            };

            if outcome.session_id.is_some() {
                last_session_id = outcome.session_id.clone();
            }
            // 为本轮用量标注执行器与模型归属，仅在 Harness 未上报真实归属时回退到节点配置。
            let mut iter_usage = outcome.usage;
            if iter_usage.provider.trim().is_empty() {
                iter_usage.provider = harness_id.clone();
            }
            if iter_usage.model.trim().is_empty() {
                iter_usage.model = resolved_model.clone().unwrap_or_default();
            }
            total_usage.add_assign(&iter_usage);
            last_output = outcome.final_output;
            let mut gate = sink.take();
            if let Some(cap_req) = cap_sink.take() {
                last_cap_req = Some(cap_req);
                last_gate = gate;
                break;
            }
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

            // 若 Agent 已显式上报 Fail / Rework / Human 门禁结论，直接尊重该结论，不被后续验证门禁覆盖。
            if let Some(ref explicit_gate) = gate
                && explicit_gate.decision != GateDecision::Pass
            {
                last_gate = gate;
                break;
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

            let verify_remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if verify_remaining.is_zero() {
                return Err(NodeError::Timeout(timeout.as_secs()));
            }
            let (verify_ok, findings, verify_log) =
                run_verification_gates(node, verification, &ctx, verify_remaining).await?;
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
            capability_request: last_cap_req,
        })
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
