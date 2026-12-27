#![deny(warnings)]
//! 工作流级管理 Agent 调用驱动：上下文装配、预算检查、Harness 调度与决策解析校验。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use flow_domain::{
    MANAGER_NODE_ID, ManagerPromptInput, format_manager_prompt, parse_manager_decision,
    render_str_strict, validate_manager_decision,
};
use flow_harness::{HarnessError, HarnessInvocation, MemoryGateSink};
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateResult, ManagerDecision, ManagerDecisionAction,
    ManagerTrigger, TokenUsage, WorkflowManagerSpec, WorkflowSnapshot, WorkspaceJumpPolicy,
};
use flow_storage::{NewInterventionParams, RunRow};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::WorkflowEngine;
use crate::manager_helpers::{collect_role_assets, create_failed_row};
use crate::report_cache::RunReportCache;
use crate::state::{RunRuntimeState, emit_flow_event};

/// 并发批次中未被静态 `OnFailure` 边兜底的失败节点上下文。
#[derive(Debug, Clone)]
pub struct FailedNodeContext {
    pub node_id: String,
    pub title: String,
    pub attempt: i32,
    pub error: String,
    pub gate_result: Option<GateResult>,
    pub report_seq: Option<u64>,
}

/// 单次管理 Agent 调用结果。
pub enum ManagerCallOutcome {
    /// 成功产出合法结构化决策（由 `manager_actions` 落地后再回填 `complete_decision`）。
    Decided {
        intervention_id: Uuid,
        decision: Box<ManagerDecision>,
        usage: TokenUsage,
    },
    /// 故障介入预算耗尽，需按 `on_exhausted` 执行兜底。
    BudgetExhausted {
        intervention_id: Uuid,
        fallback: String,
        reason: String,
    },
    /// 管理 Agent 本身执行失败/超时/决策非法，需按 `on_manager_error` 执行兜底。
    ErrorFallback {
        intervention_id: Uuid,
        fallback: String,
        reason: String,
    },
    /// 管理 Agent 调用被外部取消信号中断（严禁按 on_manager_error 吞掉取消）。
    Cancelled,
}

/// 激活管理 Agent 的输入上下文。
pub struct ManagerInvokeParams<'a> {
    pub snapshot: &'a WorkflowSnapshot,
    pub spec: &'a WorkflowManagerSpec,
    pub trigger: ManagerTrigger,
    pub failed_node: Option<&'a FailedNodeContext>,
    pub sibling_failures: &'a [FailedNodeContext],
    pub decrypted_env: &'a BTreeMap<String, String>,
    pub workspace_dir: &'a Path,
    pub sandbox_container: Option<&'a str>,
    pub cancel: &'a CancellationToken,
    pub report_cache: &'a RunReportCache,
}

/// 调用工作流级管理 Agent 并返回结构化决策或兜底结果。
pub async fn invoke_manager_agent(
    engine: &WorkflowEngine,
    run: &RunRow,
    state: &mut RunRuntimeState,
    params: ManagerInvokeParams<'_>,
) -> ManagerCallOutcome {
    let ir = &params.snapshot.workflow;
    let spec = params.spec;
    let role = spec
        .role_ref
        .as_deref()
        .and_then(|k| params.snapshot.roles.get(k))
        .cloned();
    let harness_id = spec
        .harness
        .clone()
        .or_else(|| role.as_ref().and_then(|r| r.default_harness.clone()))
        .unwrap_or_else(|| "zhuye".to_string());
    let resolved_model = spec
        .model
        .clone()
        .or_else(|| role.as_ref().and_then(|r| r.default_model.clone()));
    let resolved_effort = spec
        .effort
        .clone()
        .or_else(|| role.as_ref().and_then(|r| r.default_effort.clone()));

    let seq = engine
        .storage()
        .manager_interventions()
        .next_seq(run.id)
        .await
        .unwrap_or((state.manager_interventions as i32) + 1);
    let round = state.manager_interventions + 1;
    let cache_count = params.report_cache.entries().len() as i32;
    let cache_uri = params.report_cache.storage_uri();

    // 故障介入预算守卫（防无限自愈循环）
    if params.trigger == ManagerTrigger::NodeFailed
        && state.manager_interventions >= spec.max_interventions
    {
        let reason = format!(
            "管理 Agent 故障介入次数已达上限（{}/{}），执行兜底策略 `{}`",
            state.manager_interventions, spec.max_interventions, spec.on_exhausted
        );
        let id = create_failed_row(
            engine,
            run,
            seq,
            params.trigger,
            params.failed_node,
            &harness_id,
            resolved_model.as_deref(),
            cache_uri,
            cache_count,
            &spec.on_exhausted,
            &reason,
        )
        .await;
        let _ = engine
            .storage()
            .manager_interventions()
            .mark_terminal(
                id,
                "budget_exhausted",
                Some(&spec.on_exhausted),
                &reason,
                &json!({}),
            )
            .await;
        emit_flow_event(
            engine.storage(),
            run.id,
            Some(MANAGER_NODE_ID),
            FlowEventCategory::Control,
            "manager.budget_exhausted",
            json!({
                "intervention_id": id,
                "used": state.manager_interventions,
                "max": spec.max_interventions,
                "fallback": spec.on_exhausted,
                "reason": reason,
            }),
        )
        .await;
        return ManagerCallOutcome::BudgetExhausted {
            intervention_id: id,
            fallback: spec.on_exhausted.clone(),
            reason,
        };
    }

    let custom_prompt = match spec.prompt.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match render_str_strict(raw, &state.variables) {
            Ok(rendered) => Some(rendered),
            Err(err) => {
                let msg = format!("管理 Agent 提示词模板渲染失败: {err}");
                let id = create_failed_row(
                    engine,
                    run,
                    seq,
                    params.trigger,
                    params.failed_node,
                    &harness_id,
                    resolved_model.as_deref(),
                    cache_uri,
                    cache_count,
                    &spec.on_manager_error,
                    &msg,
                )
                .await;
                return ManagerCallOutcome::ErrorFallback {
                    intervention_id: id,
                    fallback: spec.on_manager_error.clone(),
                    reason: msg,
                };
            }
        },
        _ => None,
    };

    let (failed_error, findings_json) = if let Some(fn_ctx) = params.failed_node {
        let mut msg = fn_ctx.error.clone();
        if !params.sibling_failures.is_empty() {
            let others: Vec<String> = params
                .sibling_failures
                .iter()
                .map(|s| format!("`{}`: {}", s.node_id, s.error))
                .collect();
            msg.push_str(&format!("\n同批次其他失败节点: {}", others.join("; ")));
        }
        let fj = fn_ctx
            .gate_result
            .as_ref()
            .and_then(|g| serde_json::to_string_pretty(&g.findings).ok());
        (Some(msg), fj)
    } else {
        (None, None)
    };

    let stats_json = (params.trigger == ManagerTrigger::WorkflowCompleted).then(|| json!({"node_count": ir.nodes.len(), "cached_reports": cache_count, "failure_interventions": state.manager_interventions, "usage": state.usage_totals}).to_string());

    let prompt = format_manager_prompt(ManagerPromptInput {
        ir,
        spec,
        trigger: params.trigger,
        round,
        used_interventions: state.manager_interventions,
        custom_prompt: custom_prompt.as_deref(),
        cached_reports: params.report_cache.entries(),
        failed_node_id: params.failed_node.map(|f| f.node_id.as_str()),
        failed_error: failed_error.as_deref(),
        failed_findings_json: findings_json.as_deref(),
        run_stats_json: stats_json.as_deref(),
    });

    let intervention_res = engine
        .storage()
        .manager_interventions()
        .create(NewInterventionParams {
            run_id: run.id,
            project_id: run.project_id,
            seq,
            trigger_kind: params.trigger.as_str(),
            trigger_node_id: params.failed_node.map(|f| f.node_id.as_str()),
            trigger_node_attempt: params.failed_node.map(|f| f.attempt),
            status: "running",
            harness: &harness_id,
            model: resolved_model.as_deref(),
            report_cache_uri: cache_uri,
            cached_report_count: cache_count,
        })
        .await;
    let intervention_id = match intervention_res {
        Ok(r) => r.id,
        Err(err) => {
            tracing::error!(run_id = %run.id, error = %err, "写入管理 Agent 介入记录失败");
            return ManagerCallOutcome::ErrorFallback {
                intervention_id: Uuid::nil(),
                fallback: spec.on_manager_error.clone(),
                reason: format!("写入管理 Agent 介入记录失败: {err}"),
            };
        }
    };

    emit_flow_event(
        engine.storage(),
        run.id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.activated",
        json!({
            "intervention_id": intervention_id,
            "seq": seq,
            "trigger_kind": params.trigger.as_str(),
            "trigger_node_id": params.failed_node.map(|f| f.node_id.as_str()),
            "cached_report_count": cache_count,
            "round": round,
            "harness": harness_id,
            "model": resolved_model,
        }),
    )
    .await;

    let harness_impl = match engine.config().harnesses.get(&harness_id) {
        Ok(h) => h,
        Err(err) => {
            return finish_error_fallback(
                engine,
                run.id,
                intervention_id,
                &spec.on_manager_error,
                format!("管理 Agent Harness `{harness_id}` 未就绪: {err}"),
                &TokenUsage::default(),
            )
            .await;
        }
    };

    let (skills, mcp_servers, rules) = collect_role_assets(params.snapshot, role.as_ref());
    let scratch_dir = params
        .workspace_dir
        .join(".zhuye_flow_scratch")
        .join("_manager")
        .join(format!("seq_{seq}"));
    let _ = tokio::fs::create_dir_all(&scratch_dir).await;
    let decision_file = scratch_dir.join("manager_decision.json");

    let mut env = params.decrypted_env.clone();
    env.insert(
        "ZHUYE_FLOW_MANAGER_DECISION_FILE".to_string(),
        decision_file.to_string_lossy().into_owned(),
    );
    env.insert(
        "ZHUYE_FLOW_MANAGER_TRIGGER".to_string(),
        params.trigger.as_str().to_string(),
    );
    env.insert("ZHUYE_FLOW_MANAGER_ROUND".to_string(), round.to_string());

    let (tx, mut rx) = mpsc::channel::<FlowEvent>(128);
    let bus = engine.storage().event_bus();
    let fwd_handle = tokio::spawn(async move {
        use flow_storage::EventBus;
        while let Some(ev) = rx.recv().await {
            let _ = bus.publish(&ev).await;
        }
    });

    let inv = HarnessInvocation {
        run_id: run.id,
        node_id: MANAGER_NODE_ID.to_string(),
        prompt,
        workspace_dir: params.workspace_dir.to_path_buf(),
        scratch_dir,
        model: resolved_model.clone(),
        effort: resolved_effort,
        resume_session_id: None,
        extra_args: vec![],
        role,
        readonly: spec.readonly,
        skills,
        mcp_servers,
        rules,
        toolhub_tools: params.snapshot.toolhub_tools.values().cloned().collect(),
        toolhub_catalog: vec![],
        allow_dynamic_tool_request: false,
        artifact_root_dir: engine
            .storage()
            .blob_store()
            .local_root_dir()
            .map(Path::to_path_buf),
        docker_container: params.sandbox_container.map(ToString::to_string),
        workflow_vars: state.variables.clone(),
        env,
        gate_sink: Arc::new(MemoryGateSink::new()),
        capability_sink: None,
        event_tx: tx,
        cancel: params.cancel.clone(),
    };

    let timeout = Duration::from_secs(spec.timeout_secs.unwrap_or(300));
    let exec_cancel = params.cancel.child_token();
    let mut inv = inv;
    inv.cancel = exec_cancel.clone();
    let exec_res = tokio::select! {
        _ = params.cancel.cancelled() => {
            exec_cancel.cancel();
            Err((true, "管理 Agent 调用被取消".to_string()))
        }
        res = tokio::time::timeout(timeout, harness_impl.execute(inv)) => match res {
            Ok(Ok(out)) => Ok(out),
            Ok(Err(HarnessError::Cancelled)) => Err((true, "管理 Agent 调用被取消".to_string())),
            Ok(Err(e)) => Err((false, e.to_string())),
            Err(_) => {
                exec_cancel.cancel();
                Err((false, format!("管理 Agent 执行超时（{}s）", timeout.as_secs())))
            }
        }
    };
    let _ = fwd_handle.await;

    let out = match exec_res {
        Ok(o) => o,
        Err((true, msg)) => {
            let _ = engine
                .storage()
                .manager_interventions()
                .mark_terminal(intervention_id, "cancelled", None, &msg, &json!({}))
                .await;
            return ManagerCallOutcome::Cancelled;
        }
        Err((false, msg)) => {
            return finish_error_fallback(
                engine,
                run.id,
                intervention_id,
                &spec.on_manager_error,
                msg,
                &TokenUsage::default(),
            )
            .await;
        }
    };

    let mut usage = out.usage;
    if usage.provider.trim().is_empty() {
        usage.provider = harness_id;
    }
    if usage.model.trim().is_empty() {
        usage.model = resolved_model.unwrap_or_default();
    }
    state.usage_totals.add_assign(&usage);

    let file_raw = tokio::fs::read_to_string(&decision_file).await.ok();
    let parsed_res = if let Some(raw) = file_raw.as_deref().filter(|s| !s.trim().is_empty()) {
        parse_manager_decision(raw)
    } else {
        parse_manager_decision(&out.final_output).or_else(|e| {
            if params.trigger == ManagerTrigger::WorkflowCompleted
                && !out.final_output.trim().is_empty()
            {
                Ok(ManagerDecision {
                    action: ManagerDecisionAction::Complete,
                    reason: "管理 Agent 返回文本复盘摘要（自动归档为 complete）".to_string(),
                    summary: Some(out.final_output.clone()),
                    target_node_id: None,
                    guidance: None,
                    variables_patch: BTreeMap::new(),
                    route: vec![],
                    workspace_policy: WorkspaceJumpPolicy::Keep,
                    action_required: None,
                    input_schema: vec![],
                    next_workflow_key: None,
                    next_workflow_inputs: BTreeMap::new(),
                    next_steps: vec![],
                    capability_request: None,
                })
            } else {
                Err(e)
            }
        })
    };

    match parsed_res.and_then(|d| {
        validate_manager_decision(
            ir,
            spec,
            params.trigger,
            params.failed_node.map(|f| f.node_id.as_str()),
            &d,
        )?;
        Ok(d)
    }) {
        Ok(decision) => ManagerCallOutcome::Decided {
            intervention_id,
            decision: Box::new(decision),
            usage,
        },
        Err(msg) => {
            finish_error_fallback(
                engine,
                run.id,
                intervention_id,
                &spec.on_manager_error,
                msg,
                &usage,
            )
            .await
        }
    }
}

async fn finish_error_fallback(
    engine: &WorkflowEngine,
    run_id: Uuid,
    intervention_id: Uuid,
    fallback: &str,
    msg: String,
    usage: &TokenUsage,
) -> ManagerCallOutcome {
    let usage_json = json!(usage);
    let _ = engine
        .storage()
        .manager_interventions()
        .mark_terminal(intervention_id, "error", Some(fallback), &msg, &usage_json)
        .await;
    emit_flow_event(
        engine.storage(),
        run_id,
        Some(MANAGER_NODE_ID),
        FlowEventCategory::Control,
        "manager.error",
        json!({ "intervention_id": intervention_id, "error": msg }),
    )
    .await;
    ManagerCallOutcome::ErrorFallback {
        intervention_id,
        fallback: fallback.to_string(),
        reason: msg,
    }
}
