//! 节点人工交互挂起创建助手（从 `node_exec.rs` 拆分以控制单文件长度）。

use std::collections::BTreeMap;

use flow_protocol::{
    FlowEventCategory, GateResult, InputFieldSpec, InteractionKind, InteractionPhase,
    NodeRunStatus, TokenUsage,
};
use flow_storage::RunRow;
use serde_json::{Value, json};

use crate::node_exec::SingleNodeOutcome;
use crate::state::emit_flow_event;
use crate::{EngineError, WorkflowEngine};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_pending_interaction_outcome(
    engine: &WorkflowEngine,
    run: &RunRow,
    node_id: &str,
    kind: InteractionKind,
    prompt: &str,
    assignees: Value,
    input_schema: &[InputFieldSpec],
    reject_to: Option<&str>,
    outputs: BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    gate_result: Option<GateResult>,
    usage: TokenUsage,
    artifacts_json: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
    attempt: i32,
) -> Result<SingleNodeOutcome, EngineError> {
    let schema_json = json!(input_schema);
    let approval = engine
        .storage()
        .approvals()
        .create_interaction(
            run.id,
            run.project_id,
            node_id,
            kind,
            InteractionPhase::During,
            prompt,
            assignees,
            schema_json.clone(),
            reject_to,
            attempt,
        )
        .await?;

    let event_type = if kind == InteractionKind::Input {
        "node.waiting_input"
    } else {
        "approval.requested"
    };
    emit_flow_event(
        engine.storage(),
        run.id,
        Some(node_id),
        FlowEventCategory::Control,
        event_type,
        json!({
            "approval_id": approval.id,
            "interaction_id": approval.id,
            "kind": kind.as_str(),
            "phase": "during",
            "prompt": prompt,
            "reject_to": reject_to,
            "input_schema": schema_json,
        }),
    )
    .await;

    let mut out_map = outputs;
    out_map.insert("approval_id".to_string(), json!(approval.id));

    let status = if kind == InteractionKind::Input {
        NodeRunStatus::WaitingInput
    } else {
        NodeRunStatus::WaitingApproval
    };

    Ok(SingleNodeOutcome {
        status,
        outputs: out_map,
        promoted,
        gate_result,
        usage,
        error: None,
        artifacts_json,
        git_head_sha,
    })
}
