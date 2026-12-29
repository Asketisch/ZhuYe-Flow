#![deny(warnings)]
//! 单节点执行器驱动：严格模板渲染、重试、审批触发与执行器分派。

use std::collections::BTreeMap;
use std::path::Path;

use flow_domain::{redact_json_value, render_str_strict, resolve_node_scope};
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    GateDecision, GateResult, InteractionKind, NodeKind, NodeRunStatus, NodeSpec, TokenUsage,
    WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::git_prep::read_workspace_git_head;
use crate::state::{build_node_exec_vars, build_prompt_with_feedback};
use crate::subflow::{collect_node_artifacts, execute_subflow_node};
use crate::{EngineError, WorkflowEngine};

/// 单节点调度执行结果。
pub struct SingleNodeOutcome {
    pub status: NodeRunStatus,
    pub outputs: BTreeMap<String, Value>,
    pub promoted: BTreeMap<String, Value>,
    pub gate_result: Option<GateResult>,
    pub usage: TokenUsage,
    pub error: Option<String>,
    pub artifacts_json: BTreeMap<String, Value>,
    pub git_head_sha: Option<String>,
}

use crate::node_exec_interact::create_pending_interaction_outcome;

/// 执行单个工作流节点（含严格模板校验、自动重试、审批/等待输入创建、子工作流嵌套与产物持久化）。
#[allow(clippy::too_many_arguments)]
pub async fn run_node_attempt(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    node: &NodeSpec,
    attempt: i32,
    global_vars: &BTreeMap<String, Value>,
    decrypted_env: &BTreeMap<String, String>,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    cancel: &CancellationToken,
    depth: u8,
) -> Result<SingleNodeOutcome, EngineError> {
    let git_head_sha = read_workspace_git_head(workspace_dir).await;
    let exec_vars = build_node_exec_vars(&node.id, global_vars);
    let scope = resolve_node_scope(&exec_vars, &node.config, &node.inject_variables)
        .map_err(|e| EngineError::Domain(format!("节点 {} 模板解析错误: {e}", node.id)))?;

    let rendered_config_val = json!(scope.node_config);
    let mut prompt_vars = scope.prompt_scope.clone();
    prompt_vars.insert("config".to_string(), rendered_config_val.clone());

    if let Some(pinned_out) = crate::roadmap_ops::try_build_pinned_outcome(
        engine,
        run.id,
        &node.id,
        &run.inputs,
        scope.promoted_variables.clone(),
        git_head_sha.clone(),
    )
    .await
    {
        return Ok(pinned_out);
    }

    match &node.kind {
        NodeKind::Approval {
            prompt,
            assignee_roles,
            assignee_users,
            reject_to,
        } => {
            let rendered_prompt = render_str_strict(prompt, &prompt_vars).map_err(|e| {
                EngineError::Domain(format!("审批节点 {} 提示词渲染错误: {e}", node.id))
            })?;
            return create_pending_interaction_outcome(
                engine,
                run,
                &node.id,
                InteractionKind::Approval,
                &rendered_prompt,
                json!({ "roles": assignee_roles, "users": assignee_users }),
                &[],
                reject_to.as_deref(),
                BTreeMap::new(),
                scope.promoted_variables,
                None,
                TokenUsage::default(),
                BTreeMap::new(),
                git_head_sha,
                attempt,
            )
            .await;
        }
        NodeKind::SubFlow {
            workflow_ref,
            version_pin,
            input_mapping,
            mode,
            output_mapping,
            on_failure,
            sandbox_policy,
            ..
        } => {
            return execute_subflow_node(
                engine,
                run,
                &snapshot.workflow.key,
                node,
                attempt,
                workflow_ref,
                *version_pin,
                input_mapping,
                *mode,
                output_mapping,
                *on_failure,
                *sandbox_policy,
                &prompt_vars,
                scope.promoted_variables,
                cancel,
                depth,
            )
            .await;
        }
        NodeKind::Task { executor } if executor == "toolhub_publish" => {
            return crate::toolhub_publish::execute_toolhub_publish_node(
                engine,
                run,
                node,
                &rendered_config_val,
                &prompt_vars,
                scope.promoted_variables,
                workspace_dir,
                git_head_sha,
            )
            .await;
        }
        NodeKind::Task { executor } if executor == "toolhub_bind" => {
            return crate::toolhub_publish::execute_toolhub_bind_node(
                engine,
                run,
                &rendered_config_val,
                &prompt_vars,
                scope.promoted_variables,
                git_head_sha,
            )
            .await;
        }
        _ => {}
    }

    let exec_kind = match &node.kind {
        NodeKind::Task { executor } => executor.as_str(),
        NodeKind::Agent { .. } => "agent",
        NodeKind::Join => "join",
        NodeKind::Approval { .. } | NodeKind::SubFlow { .. } => unreachable!(),
    };
    let executor = engine
        .config()
        .nodes
        .get(exec_kind)
        .map_err(|e| EngineError::Execution(e.to_string()))?;

    let mut effective_config = rendered_config_val;
    if let NodeKind::Agent { node_prompt, .. } = &node.kind {
        // 先单次严格渲染 `node_prompt`（`config.prompt` 已由 `resolve_node_scope` 渲染），再拼接人工反馈/引导防 SSTI。
        let base_prompt = if let Some(p) = effective_config.get("prompt").and_then(|v| v.as_str()) {
            p.to_string()
        } else if let Some(raw_np) = node_prompt.as_deref() {
            render_str_strict(raw_np, &prompt_vars).map_err(|e| {
                EngineError::Domain(format!("Agent 节点 {} 提示词渲染错误: {e}", node.id))
            })?
        } else {
            node.title.clone()
        };
        let mut augmented = build_prompt_with_feedback(&node.id, &base_prompt, &prompt_vars);
        crate::toolhub_publish::append_knowledge_connectors_prompt(
            engine.storage(),
            run.project_id,
            run.triggered_by,
            &mut augmented,
        )
        .await;
        crate::phase_watchdog::drain_pending_steers_into_prompt(
            engine.storage(),
            run.id,
            &node.id,
            &mut augmented,
        )
        .await;
        if let Value::Object(map) = &mut effective_config {
            map.insert("prompt".to_string(), json!(augmented));
        }
    }

    let (effective_sandbox, raw_env) = match &node.sandbox {
        Some(patch) => sandbox.apply_override(patch, decrypted_env),
        None => (sandbox.clone(), decrypted_env.clone()),
    };
    let secret_policies = engine.resolve_secret_policies(run).await;
    let (mut effective_env, extra_sensitive_fields) = crate::secret_policy::filter_env_for_node(
        &raw_env,
        &secret_policies,
        &node.kind,
        exec_kind,
    );
    if let NodeKind::Agent {
        role_ref,
        harness,
        model,
        ..
    } = &node.kind
    {
        let role_spec = role_ref.as_deref().and_then(|rk| snapshot.roles.get(rk));
        let harness_id = harness
            .clone()
            .or_else(|| role_spec.and_then(|r| r.default_harness.clone()))
            .or_else(|| {
                effective_config
                    .get("harness")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "zhuye".to_string());
        let exec_cfgs = engine.resolve_executor_configs(run).await;
        if let Some(cfg) = exec_cfgs.get(&harness_id.to_ascii_lowercase()) {
            let proto = flow_protocol::ModelApiProtocol::parse_str(&cfg.api_protocol)
                .unwrap_or_else(|| flow_domain::default_api_protocol_for_executor(&harness_id));
            flow_domain::inject_executor_config_env(
                &harness_id,
                proto,
                &cfg.base_url,
                cfg.api_key.as_deref(),
                &cfg.default_model,
                &mut effective_env,
            );
            let explicit_model = model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "default")
                .or_else(|| {
                    role_spec
                        .and_then(|r| r.default_model.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && *s != "default")
                });
            let def_m = cfg.default_model.trim();
            if explicit_model.is_none()
                && !def_m.is_empty()
                && def_m != "default"
                && let Value::Object(map) = &mut effective_config
                && map
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "default")
                    .is_none()
            {
                map.insert("model".to_string(), json!(def_m));
            }
        }
    }

    let (mut out, total_usage) = match crate::retry_policy::execute_with_retry_and_timeout(
        engine,
        run,
        snapshot,
        node,
        executor.as_ref(),
        attempt,
        &effective_config,
        &prompt_vars,
        &effective_env,
        workspace_dir,
        &effective_sandbox,
        cancel,
    )
    .await
    {
        crate::retry_policy::RetryExecResult::Succeeded(out, usage) => (*out, usage),
        crate::retry_policy::RetryExecResult::Cancelled(usage, reason) => {
            return Ok(SingleNodeOutcome {
                status: NodeRunStatus::Cancelled,
                outputs: BTreeMap::new(),
                promoted: BTreeMap::new(),
                gate_result: None,
                usage,
                error: Some(reason),
                artifacts_json: BTreeMap::new(),
                git_head_sha,
            });
        }
        crate::retry_policy::RetryExecResult::Exhausted(last_err, usage) => {
            let reason = last_err
                .clone()
                .unwrap_or_else(|| "节点执行失败".to_string());
            crate::phase_watchdog::record_node_failure_reason(
                engine.storage(),
                run.id,
                &node.id,
                attempt,
                &reason,
            )
            .await;
            if node.policy.on_error == flow_protocol::NodeErrorStrategy::DefaultValue
                || node.policy.allow_failure
            {
                let mut outputs = BTreeMap::new();
                if let Some(def) = &node.policy.default_output {
                    if let Value::Object(map) = def {
                        outputs.extend(map.clone());
                    } else {
                        outputs.insert("output".to_string(), def.clone());
                    }
                }
                outputs.insert("_soft_failed_error".to_string(), json!(reason));
                return Ok(SingleNodeOutcome {
                    status: NodeRunStatus::Succeeded,
                    outputs,
                    promoted: scope.promoted_variables,
                    gate_result: Some(GateResult {
                        decision: GateDecision::Pass,
                        reason: format!("软失败降级通过: {reason}"),
                        ..Default::default()
                    }),
                    usage,
                    error: Some(reason),
                    artifacts_json: BTreeMap::new(),
                    git_head_sha,
                });
            }
            return Ok(SingleNodeOutcome {
                status: NodeRunStatus::Failed,
                outputs: BTreeMap::new(),
                promoted: BTreeMap::new(),
                gate_result: Some(GateResult {
                    decision: GateDecision::Fail,
                    reason,
                    ..Default::default()
                }),
                usage,
                error: last_err,
                artifacts_json: BTreeMap::new(),
                git_head_sha,
            });
        }
    };
    out.usage = total_usage;

    let artifacts_json =
        match collect_node_artifacts(engine, run.id, attempt, node, workspace_dir).await {
            Ok(map) => map,
            Err(err) => {
                return Ok(SingleNodeOutcome {
                    status: NodeRunStatus::Failed,
                    outputs: out.outputs,
                    promoted: BTreeMap::new(),
                    gate_result: Some(GateResult {
                        decision: GateDecision::Fail,
                        reason: err.to_string(),
                        ..Default::default()
                    }),
                    usage: out.usage,
                    error: Some(err.to_string()),
                    artifacts_json: BTreeMap::new(),
                    git_head_sha,
                });
            }
        };

    // 若 Agent 节点在执行期发起了动态能力扩展请求，则交由独立造工具编排器处理（双模式挂起或异步）。
    if let Some(cap_req) = out.capability_request.take() {
        return crate::capability_forge::handle_capability_request(
            engine,
            run,
            snapshot,
            node,
            attempt,
            cap_req,
            out.outputs,
            scope.promoted_variables,
            out.usage,
            artifacts_json,
            git_head_sha,
            global_vars,
        )
        .await;
    }

    // 若 Agent 节点在执行期发起了动态子工作流调用请求，则按策略挂起父流并异步派发子流。
    if let Some(sf_req) = out.subflow_request.take() {
        return crate::subflow_dispatch::handle_dynamic_subflow_request(
            engine,
            run,
            snapshot,
            node,
            attempt,
            sf_req,
            out.outputs,
            scope.promoted_variables,
            out.usage,
            artifacts_json,
            git_head_sha,
            global_vars,
            depth,
        )
        .await;
    }

    if let Some(gate) = &out.gate_result
        && gate.decision == GateDecision::Human
    {
        let prompt = gate
            .action_required
            .as_deref()
            .unwrap_or(&gate.reason)
            .to_string();
        let kind = if gate.input_schema.is_empty() {
            InteractionKind::Approval
        } else {
            InteractionKind::Input
        };
        let mut redacted_outputs = out.outputs;
        for v in redacted_outputs.values_mut() {
            *v = redact_json_value(v);
        }
        return create_pending_interaction_outcome(
            engine,
            run,
            &node.id,
            kind,
            &prompt,
            json!({ "roles": [], "users": [] }),
            &gate.input_schema,
            node.policy.reject_to.as_deref(),
            redacted_outputs,
            scope.promoted_variables,
            Some(gate.clone()),
            out.usage,
            artifacts_json,
            git_head_sha,
            attempt,
        )
        .await;
    }

    let status = match out.gate_result.as_ref().map(|g| g.decision) {
        Some(GateDecision::Fail) => NodeRunStatus::Failed,
        _ => NodeRunStatus::Succeeded,
    };
    let err = if status == NodeRunStatus::Failed {
        let msg = out.gate_result.as_ref().map(|g| g.reason.clone());
        if let Some(ref m) = msg {
            crate::phase_watchdog::record_node_failure_reason(
                engine.storage(),
                run.id,
                &node.id,
                attempt,
                m,
            )
            .await;
        }
        msg
    } else {
        None
    };

    let outputs = if extra_sensitive_fields.is_empty() {
        out.outputs
    } else {
        out.outputs
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    flow_domain::redact_named_fields(&v, &extra_sensitive_fields),
                )
            })
            .collect()
    };
    Ok(SingleNodeOutcome {
        status,
        outputs,
        promoted: scope.promoted_variables,
        gate_result: out.gate_result,
        usage: out.usage,
        error: err,
        artifacts_json,
        git_head_sha,
    })
}
