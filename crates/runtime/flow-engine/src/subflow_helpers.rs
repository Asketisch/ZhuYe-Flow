#![deny(warnings)]
//! 子工作流挂起对账与管理 Agent `trigger_workflow(wait_and_resume=true)` 辅助模块（保持 `reconcile.rs` 与 `manager_actions.rs` ≤500 行）。

use std::collections::BTreeMap;

use flow_domain::{MANAGER_NODE_ID, redact_json_value};
use flow_protocol::{
    EdgeSpec, FlowEventCategory, ManagerDecision, NodeKind, NodeSpec, RunStatus,
    SubFlowFailurePolicy, SubFlowSandboxPolicy, WorkflowSnapshot,
};
use flow_storage::RunRow;
use serde_json::json;
use uuid::Uuid;

use crate::manager_actions::ManagerLoopDirective;
use crate::manager_helpers::{mark_completion_done, trigger_downstream_workflow};
use crate::resume::finalize_resumed_pass;
use crate::state::{RunRuntimeState, emit_flow_event};
use crate::subflow_dispatch::{SuspendSubflowParams, launch_and_record_subflow};
use crate::{EngineError, WorkflowEngine};

/// 对账处于 `WaitingSubflow` / 挂起态的 `SubFlow` 节点，返回 `(是否已处理继续循环, 可选致命错误)`。
pub(crate) async fn reconcile_subflow_node(
    engine: &WorkflowEngine,
    run_id: Uuid,
    node: &NodeSpec,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
) -> Result<(bool, Option<String>), EngineError> {
    let NodeKind::SubFlow {
        output_mapping,
        on_failure,
        ..
    } = &node.kind
    else {
        return Ok((false, None));
    };
    let Some(child_id) = state
        .nodes
        .get(&node.id)
        .and_then(|t| t.outputs.get("child_run_id"))
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        return Ok((false, None));
    };
    let Some(child_run) = engine.storage().runs().get_by_id(child_id).await? else {
        return Ok((false, None));
    };

    if child_run.status == "succeeded" {
        let mut promoted_out = BTreeMap::new();
        if let Some(child_vars_obj) = child_run.variables.as_object() {
            for (parent_var, child_expr) in output_mapping {
                if let Some(v) = child_vars_obj.get(child_expr.trim()) {
                    promoted_out.insert(parent_var.clone(), redact_json_value(v));
                }
            }
        }
        let extra_out = BTreeMap::from([
            ("child_run_id".to_string(), json!(child_run.id)),
            ("child_status".to_string(), json!(child_run.status)),
            (
                "child_variables".to_string(),
                redact_json_value(&child_run.variables),
            ),
        ]);
        finalize_resumed_pass(
            engine,
            run_id,
            &node.id,
            edges,
            state,
            None,
            "子工作流通过",
            extra_out,
            promoted_out,
        )
        .await?;
        return Ok((true, None));
    }
    if matches!(child_run.status.as_str(), "failed" | "cancelled") {
        if *on_failure == SubFlowFailurePolicy::ContinueWithError {
            let extra_out = BTreeMap::from([
                ("child_run_id".to_string(), json!(child_run.id)),
                ("child_status".to_string(), json!(child_run.status)),
                ("child_error".to_string(), json!(child_run.error)),
            ]);
            finalize_resumed_pass(
                engine,
                run_id,
                &node.id,
                edges,
                state,
                None,
                "子工作流失败但按 continue_with_error 放行",
                extra_out,
                BTreeMap::new(),
            )
            .await?;
            return Ok((true, None));
        }
        let detail = child_run
            .error
            .as_deref()
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        return Ok((
            true,
            Some(format!(
                "子工作流 `{child_id}` 已终止（{}）{detail}",
                child_run.status
            )),
        ));
    }
    Ok((false, None))
}

/// 处理管理 Agent `ManagerDecisionAction::TriggerWorkflow`（支持 `wait_and_resume` 挂起等待子流）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_manager_trigger_workflow(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    state: &mut RunRuntimeState,
    intervention_id: Uuid,
    decision: &ManagerDecision,
) -> (ManagerLoopDirective, Option<Uuid>) {
    let next_key = decision
        .next_workflow_key
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    if decision.wait_and_resume {
        let allowed = snapshot
            .workflow
            .manager
            .as_ref()
            .map(|m| &m.allowed_next_workflows);
        if let Some(list) = allowed
            && !list.is_empty()
            && !list.iter().any(|k| k == next_key)
        {
            return (
                ManagerLoopDirective::Fail(format!(
                    "管理 Agent 触发下游工作流 `{next_key}` 不在 allowed_next_workflows 白名单内"
                )),
                None,
            );
        }
        return match launch_and_record_subflow(
            engine,
            SuspendSubflowParams {
                parent_run: run,
                parent_workflow_key: &snapshot.workflow.key,
                parent_node_id: MANAGER_NODE_ID,
                parent_attempt: 1,
                source_kind: "manager",
                workflow_ref: next_key,
                version_pin: None,
                raw_inputs: decision.next_workflow_inputs.clone(),
                wait_and_resume: true,
                on_failure: SubFlowFailurePolicy::FallbackApproval,
                sandbox_policy: SubFlowSandboxPolicy::Isolate,
                output_mapping: BTreeMap::new(),
                parent_vars: &state.variables,
                parent_depth: flow_domain::extract_subflow_depth(&state.variables, 0),
            },
        )
        .await
        {
            Ok(child_run) => {
                state
                    .variables
                    .insert("_manager_next_run_id".to_string(), json!(child_run.id));
                (
                    ManagerLoopDirective::Suspend(RunStatus::WaitingSubflow),
                    Some(child_run.id),
                )
            }
            Err(err) => (
                ManagerLoopDirective::Fail(format!(
                    "管理 Agent 挂起触发子工作流 `{next_key}` 失败: {err}"
                )),
                None,
            ),
        };
    }

    match trigger_downstream_workflow(engine, run, next_key, &decision.next_workflow_inputs).await {
        Ok(child_id) => {
            state
                .variables
                .insert("_manager_next_run_id".to_string(), json!(child_id));
            emit_flow_event(
                engine.storage(),
                run.id,
                Some(MANAGER_NODE_ID),
                FlowEventCategory::Control,
                "manager.workflow_triggered",
                json!({
                    "intervention_id": intervention_id,
                    "next_workflow_key": next_key,
                    "triggered_run_id": child_id,
                }),
            )
            .await;
            mark_completion_done(state);
            (ManagerLoopDirective::FinishSucceeded, Some(child_id))
        }
        Err(err) => (
            ManagerLoopDirective::Fail(format!(
                "管理 Agent 触发下游工作流 `{next_key}` 失败: {err}"
            )),
            None,
        ),
    }
}
