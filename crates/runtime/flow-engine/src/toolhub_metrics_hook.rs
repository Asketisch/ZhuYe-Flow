#![deny(warnings)]
//! ToolHub 调用指标上报与自迭代/评议字段落库辅助。

use std::collections::BTreeMap;

use flow_protocol::{CapabilityRequestPayload, NodeRunStatus, WorkflowSnapshot};
use flow_storage::{PgStorage, RecordToolInvocationParams, RunRow};
use serde_json::{Value, json};
use uuid::Uuid;

/// 写入 `capability_requests` 评议/自迭代扩展列，并返回目标工具历史测试用例 JSON。
pub(crate) async fn persist_council_and_collect_prev_cases(
    storage: &PgStorage,
    request_id: Uuid,
    request: &CapabilityRequestPayload,
    snapshot: &WorkflowSnapshot,
) -> Value {
    let council_json = request.council_verdict.as_ref().map(|v| json!(v));
    let _ = storage
        .toolhub_metrics()
        .set_request_council_fields(
            request_id,
            request.action.as_str(),
            request.target_tool_key.as_deref(),
            request.target_tool_version.as_deref(),
            request.failure_evidence.as_deref(),
            council_json.as_ref(),
        )
        .await;
    request
        .target_tool_key
        .as_deref()
        .and_then(|k| snapshot.toolhub_tools.get(k))
        .map(|s| json!(s.test_cases))
        .unwrap_or_else(|| json!([]))
}

/// 当节点为 `executor = "toolhub"` 时记录一条调用指标流水。
pub(crate) async fn record_toolhub_invocation_if_needed(
    storage: &PgStorage,
    run: &RunRow,
    node_id: &str,
    exec_kind: &str,
    outputs: &BTreeMap<String, Value>,
    status: NodeRunStatus,
    err: Option<&str>,
) {
    if exec_kind != "toolhub" {
        return;
    }
    let Some(tool_key) = outputs.get("tool_key").and_then(Value::as_str) else {
        return;
    };
    let tool_version = outputs
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.1.0");
    let duration_ms = outputs
        .get("duration_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, i32::MAX as i64) as i32;
    let ok = outputs
        .get("ok")
        .and_then(Value::as_bool)
        .unwrap_or(status == NodeRunStatus::Succeeded);
    let tool_id = storage
        .toolhub()
        .get_by_key(run.project_id, tool_key)
        .await
        .ok()
        .flatten()
        .map(|t| t.id);
    let _ = storage
        .toolhub_metrics()
        .record_invocation(RecordToolInvocationParams {
            project_id: run.project_id,
            tool_id,
            tool_key,
            tool_version,
            run_id: Some(run.id),
            node_id: Some(node_id),
            ok,
            duration_ms,
            error_summary: if ok { None } else { err },
        })
        .await;
}

/// 统一完成节点结果收口：失败原因落库、ToolHub 指标上报与敏感字段脱敏。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn finalize_node_outcome(
    storage: &PgStorage,
    run: &RunRow,
    node_id: &str,
    attempt: i32,
    exec_kind: &str,
    out: flow_nodes::NodeOutput,
    promoted: BTreeMap<String, Value>,
    artifacts_json: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
    extra_sensitive_fields: &[String],
) -> crate::node_exec::SingleNodeOutcome {
    let status = match out.gate_result.as_ref().map(|g| g.decision) {
        Some(flow_protocol::GateDecision::Fail) => NodeRunStatus::Failed,
        _ => NodeRunStatus::Succeeded,
    };
    let err = if status == NodeRunStatus::Failed {
        let msg = out.gate_result.as_ref().map(|g| g.reason.clone());
        if let Some(ref m) = msg {
            crate::phase_watchdog::record_node_failure_reason(storage, run.id, node_id, attempt, m)
                .await;
        }
        msg
    } else {
        None
    };
    record_toolhub_invocation_if_needed(
        storage,
        run,
        node_id,
        exec_kind,
        &out.outputs,
        status,
        err.as_deref(),
    )
    .await;
    let outputs = if extra_sensitive_fields.is_empty() {
        out.outputs
    } else {
        out.outputs
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    flow_domain::redact_named_fields(&v, extra_sensitive_fields),
                )
            })
            .collect()
    };
    crate::node_exec::SingleNodeOutcome {
        status,
        outputs,
        promoted,
        gate_result: out.gate_result,
        usage: out.usage,
        error: err,
        artifacts_json,
        git_head_sha,
    }
}
