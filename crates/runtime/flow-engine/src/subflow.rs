#![deny(warnings)]
//! 子工作流调用（`SubFlow`）与节点产物归档辅助逻辑。

use std::collections::BTreeMap;
use std::path::Path;

use flow_domain::{redact_json_value, render_value_strict};
use flow_nodes::resolve_workspace_rel_path;
use flow_protocol::{GateDecision, GateResult, NodeRunStatus, NodeSpec, RunStatus};
use flow_storage::RunRow;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::node_exec::SingleNodeOutcome;
use crate::{EngineError, WorkflowEngine};

/// 校验并归档节点声明的输出产物（同时解析 JSON 产物供 `ArtifactPointer` 边求值）。
pub async fn collect_node_artifacts(
    engine: &WorkflowEngine,
    run_id: Uuid,
    attempt: i32,
    node: &NodeSpec,
    workspace_dir: &Path,
) -> Result<BTreeMap<String, Value>, EngineError> {
    let mut parsed_json = BTreeMap::new();
    for contract in &node.artifact_outputs {
        let full_path = resolve_workspace_rel_path(workspace_dir, &contract.path)
            .map_err(|e| EngineError::Execution(e.to_string()))?;
        match tokio::fs::read(&full_path).await {
            Ok(bytes) => {
                let size_bytes = bytes.len() as i64;
                let (storage_uri, sha256) = engine
                    .storage()
                    .blob_store()
                    .put_bytes(run_id, &contract.path, &bytes)
                    .await?;
                let media_type = contract.media_type.as_deref().unwrap_or("text/markdown");
                engine
                    .storage()
                    .artifacts()
                    .record_artifact(
                        run_id,
                        &node.id,
                        attempt,
                        &contract.name,
                        &contract.path,
                        media_type,
                        &storage_uri,
                        &sha256,
                        size_bytes,
                    )
                    .await?;

                let is_json = media_type.contains("json") || contract.path.ends_with(".json");
                if is_json && let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                    parsed_json.insert(contract.name.clone(), redact_json_value(&val));
                }
            }
            Err(_) if !contract.required => {}
            Err(e) => {
                return Err(EngineError::Execution(format!(
                    "节点 {} 必填产物 `{}`（{}）缺失或不可读: {e}",
                    node.id, contract.name, contract.path
                )));
            }
        }
    }
    Ok(parsed_json)
}

/// 触发子工作流 Run（默认 `SuspendAndResume` 释放父租约，亦兼容 `Inline` 同步内联模式）。
#[allow(clippy::too_many_arguments)]
pub async fn execute_subflow_node(
    engine: &WorkflowEngine,
    parent_run: &RunRow,
    parent_workflow_key: &str,
    node: &NodeSpec,
    attempt: i32,
    workflow_ref: &str,
    version_pin: Option<i32>,
    input_mapping: &BTreeMap<String, String>,
    mode: flow_protocol::SubFlowExecutionMode,
    output_mapping: &BTreeMap<String, String>,
    on_failure: flow_protocol::SubFlowFailurePolicy,
    sandbox_policy: flow_protocol::SubFlowSandboxPolicy,
    prompt_vars: &BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    cancel: &CancellationToken,
    depth: u8,
) -> Result<SingleNodeOutcome, EngineError> {
    let mut child_inputs_map = BTreeMap::new();
    for (k, expr) in input_mapping {
        let rendered = render_value_strict(&Value::String(expr.clone()), prompt_vars)
            .map_err(|e| EngineError::Domain(format!("SubFlow 入参映射失败: {e}")))?;
        child_inputs_map.insert(k.clone(), rendered);
    }

    if mode == flow_protocol::SubFlowExecutionMode::SuspendAndResume {
        let cur_depth = flow_domain::extract_subflow_depth(prompt_vars, depth);
        if cur_depth >= flow_domain::HARD_MAX_SUBFLOW_DEPTH {
            return Err(EngineError::MaxSubflowDepth);
        }
        let child_run = crate::subflow_dispatch::launch_and_record_subflow(
            engine,
            crate::subflow_dispatch::SuspendSubflowParams {
                parent_run,
                parent_workflow_key,
                parent_node_id: &node.id,
                parent_attempt: attempt,
                source_kind: "static_node",
                workflow_ref,
                version_pin,
                raw_inputs: child_inputs_map,
                wait_and_resume: true,
                on_failure,
                sandbox_policy,
                output_mapping: output_mapping.clone(),
                parent_vars: prompt_vars,
                parent_depth: cur_depth,
            },
        )
        .await?;
        let outputs = BTreeMap::from([
            ("child_run_id".to_string(), json!(child_run.id)),
            ("child_workflow_key".to_string(), json!(workflow_ref)),
            ("child_status".to_string(), json!("queued")),
        ]);
        return Ok(SingleNodeOutcome {
            status: NodeRunStatus::WaitingSubflow,
            outputs,
            promoted,
            gate_result: Some(GateResult {
                decision: GateDecision::Human,
                reason: format!(
                    "已派发子工作流 `{workflow_ref}`（Run {}），父工作流已挂起释放租约等待唤醒",
                    child_run.id
                ),
                ..Default::default()
            }),
            usage: flow_protocol::TokenUsage::default(),
            error: None,
            artifacts_json: BTreeMap::new(),
            git_head_sha: None,
        });
    }

    let child_inputs: serde_json::Map<String, Value> = child_inputs_map.into_iter().collect();

    let (wf_id, rev, child_snap) = if let Some(pin) = version_pin {
        let wf = engine
            .storage()
            .workflows()
            .get_by_key(parent_run.project_id, workflow_ref)
            .await?
            .ok_or_else(|| EngineError::Domain(format!("子工作流 `{workflow_ref}` 不存在")))?;
        let rev_row = engine
            .storage()
            .workflows()
            .get_revision(wf.id, pin)
            .await?
            .ok_or_else(|| {
                EngineError::Domain(format!("子工作流 `{workflow_ref}` 修订 v{pin} 不存在"))
            })?;
        let pinned_wf = flow_storage::WorkflowRow {
            published_revision: Some(pin),
            current_revision: pin,
            source_toml: rev_row.source_toml,
            resolved_ir: rev_row.resolved_ir,
            ..wf
        };
        let snap = flow_storage::run_launch::freeze_snapshot(engine.storage(), &pinned_wf).await?;
        (pinned_wf.id, pin, snap)
    } else {
        engine
            .freeze_snapshot(parent_run.project_id, workflow_ref)
            .await?
    };
    let snap_json = serde_json::to_value(&child_snap)
        .map_err(|e| EngineError::InvalidSnapshot(e.to_string()))?;

    let child_run = engine
        .storage()
        .runs()
        .create_run(
            parent_run.project_id,
            wf_id,
            rev,
            Some(parent_run.id),
            parent_run.triggered_by,
            snap_json,
            Value::Object(child_inputs.clone()),
            Value::Object(child_inputs),
        )
        .await?;
    let claimed = engine
        .storage()
        .runs()
        .claim_specific_run(
            child_run.id,
            // 与 engine 内部 finish_or_suspend_lease 使用同一 worker_id，避免租约围栏拒写子工作流终态
            &engine.config().worker_id,
            60,
        )
        .await?
        .unwrap_or(child_run);

    // 内联执行期间为子 Run 续期租约，避免超过 60s 后被其他 Worker 误判超时抢占。
    let child_cancel = cancel.child_token();
    let hb_cancel = child_cancel.clone();
    let hb_storage = engine.storage().clone();
    let hb_worker = engine.config().worker_id.clone();
    let hb_child_id = claimed.id;
    let hb_gen = claimed.execution_generation;
    let hb_task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(20));
        tick.tick().await;
        loop {
            tokio::select! {
                _ = hb_cancel.cancelled() => break,
                _ = tick.tick() => {
                    if let Ok(false) = hb_storage.runs().renew_lease(hb_child_id, &hb_worker, hb_gen, 60).await {
                        hb_cancel.cancel();
                        break;
                    }
                }
            }
        }
    });

    let child_res = engine
        .execute_run_with_depth(&claimed, child_cancel.clone(), depth + 1)
        .await;
    child_cancel.cancel();
    let _ = hb_task.await;
    let child_out = child_res?;
    let final_child = engine
        .storage()
        .runs()
        .get_by_id(claimed.id)
        .await?
        .unwrap_or(claimed);

    let outputs = BTreeMap::from([
        ("child_run_id".to_string(), json!(final_child.id)),
        ("child_status".to_string(), json!(child_out.status.as_str())),
        (
            "child_variables".to_string(),
            redact_json_value(&final_child.variables),
        ),
    ]);
    let status = match child_out.status {
        RunStatus::Succeeded => NodeRunStatus::Succeeded,
        RunStatus::WaitingInput => NodeRunStatus::WaitingInput,
        RunStatus::WaitingCapability => NodeRunStatus::WaitingCapability,
        RunStatus::WaitingSubflow => NodeRunStatus::WaitingSubflow,
        RunStatus::WaitingApproval | RunStatus::Paused => NodeRunStatus::WaitingApproval,
        RunStatus::Cancelled => NodeRunStatus::Cancelled,
        _ => NodeRunStatus::Failed,
    };

    Ok(SingleNodeOutcome {
        status,
        outputs,
        promoted,
        gate_result: Some(GateResult {
            decision: match status {
                NodeRunStatus::Succeeded => GateDecision::Pass,
                NodeRunStatus::WaitingInput
                | NodeRunStatus::WaitingApproval
                | NodeRunStatus::WaitingCapability
                | NodeRunStatus::WaitingSubflow => GateDecision::Human,
                _ => GateDecision::Fail,
            },
            reason: format!(
                "子工作流 `{workflow_ref}` 状态: {}",
                child_out.status.as_str()
            ),
            ..Default::default()
        }),
        usage: child_out.usage,
        error: child_out.error,
        artifacts_json: BTreeMap::new(),
        git_head_sha: None,
    })
}
