#![deny(warnings)]
//! Run 状态重建、变量投影与持久化辅助逻辑。

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use flow_domain::{redact_json_value, select_outgoing_edges};
use flow_protocol::{
    EdgeSpec, FlowEvent, FlowEventCategory, GateResult, NodeRunStatus, RouteDecision,
    RuntimeBreakpoints, TokenUsage, WorkflowIr,
};
use flow_storage::{ApprovalRow, EventBus, NodeRunRow, PgStorage, RunRow};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::EngineError;

/// 节点在当前调度窗口内的运行时追踪态。
#[derive(Debug, Clone)]
pub struct NodeTracker {
    pub status: NodeRunStatus,
    pub attempt: i32,
    pub attempt_reserved: bool,
    pub rework_count: i32,
    pub exec_count: u32,
    pub outputs: BTreeMap<String, Value>,
    pub gate_result: Option<GateResult>,
    pub route_decision: Option<RouteDecision>,
    pub error: Option<String>,
    pub interaction_phase: Option<String>,
    pub before_satisfied: bool,
    pub usage: TokenUsage,
    pub git_head_sha: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
}

impl Default for NodeTracker {
    fn default() -> Self {
        Self {
            status: NodeRunStatus::Pending,
            attempt: 0,
            attempt_reserved: false,
            rework_count: 0,
            exec_count: 0,
            outputs: BTreeMap::new(),
            gate_result: None,
            route_decision: None,
            error: None,
            interaction_phase: None,
            before_satisfied: false,
            usage: TokenUsage::default(),
            git_head_sha: None,
            started_at: None,
        }
    }
}

/// 整次 Run 内存态投影（可从 PG 行记录无损水合）。
pub struct RunRuntimeState {
    pub variables: BTreeMap<String, Value>,
    pub usage_totals: TokenUsage,
    pub nodes: HashMap<String, NodeTracker>,
    pub edge_activated: HashMap<usize, bool>,
    pub artifacts_json: BTreeMap<String, Value>,
    pub total_steps: u64,
    pub runtime_breakpoints: RuntimeBreakpoints,
    pub manual_jump_count: u64,
    pub manager_interventions: u32,
    pub manager_completion_done: bool,
}

/// 根据 PG `runs` / `node_runs` / `approvals` 行重建断点续跑状态。
pub fn hydrate_state(
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    run: &RunRow,
    node_rows: &[NodeRunRow],
    approvals: &[ApprovalRow],
) -> RunRuntimeState {
    let mut variables = BTreeMap::new();
    for (k, v) in &ir.defaults {
        variables.insert(k.clone(), v.clone());
    }
    if let Some(obj) = run.inputs.as_object() {
        for (k, v) in obj {
            variables.insert(k.clone(), v.clone());
        }
        variables.insert("inputs".to_string(), run.inputs.clone());
    }
    if let Some(obj) = run.variables.as_object() {
        for (k, v) in obj {
            variables.insert(k.clone(), v.clone());
        }
    }

    let usage_totals: TokenUsage =
        serde_json::from_value(run.usage_totals.clone()).unwrap_or_default();

    let mut nodes: HashMap<String, NodeTracker> = ir
        .nodes
        .iter()
        .map(|n| (n.id.clone(), NodeTracker::default()))
        .collect();

    let mut total_steps = 0u64;
    for row in node_rows {
        if row.is_finally {
            continue;
        }
        total_steps += 1;
        let entry = nodes.entry(row.node_id.clone()).or_default();
        entry.attempt = entry.attempt.max(row.attempt);
        entry.exec_count = entry.exec_count.saturating_add(1);
        if row.status == "reworked" {
            entry.rework_count = entry.rework_count.max(row.rework_count);
            entry.status = NodeRunStatus::Pending;
            entry.attempt_reserved = false;
            entry.outputs.clear();
            entry.gate_result = None;
            entry.route_decision = None;
            entry.error = None;
            entry.interaction_phase = None;
            entry.before_satisfied = false;
            entry.usage = TokenUsage::default();
            entry.git_head_sha = None;
            continue;
        }

        let parsed_status = match row.status.as_str() {
            "succeeded" => NodeRunStatus::Succeeded,
            "failed" => NodeRunStatus::Failed,
            "skipped" => NodeRunStatus::Skipped,
            "paused" => NodeRunStatus::Paused,
            "waiting_input" => NodeRunStatus::WaitingInput,
            "waiting_approval" => NodeRunStatus::WaitingApproval,
            "waiting_capability" => NodeRunStatus::WaitingCapability,
            "waiting_subflow" => NodeRunStatus::WaitingSubflow,
            "cancelled" => NodeRunStatus::Cancelled,
            // 崩溃恢复场景：此前处于 running 且被新 Worker 接管，重置为 Pending 重跑。
            _ => NodeRunStatus::Pending,
        };
        entry.status = parsed_status;
        entry.rework_count = row.rework_count;
        entry.interaction_phase = row.interaction_phase.clone();
        entry.git_head_sha = row.git_head_sha.clone();
        entry.started_at = row.started_at;
        entry.usage = serde_json::from_value(row.usage.clone()).unwrap_or_default();
        entry.attempt_reserved = row.interaction_phase.as_deref() == Some("before")
            && matches!(
                parsed_status,
                NodeRunStatus::Paused | NodeRunStatus::WaitingInput | NodeRunStatus::Pending
            );
        if let Some(obj) = row.outputs.as_object() {
            entry.outputs = obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        entry.gate_result = row
            .gate_result
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        entry.route_decision = row
            .route_decision
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        entry.error = row.error.clone();
    }

    // 同步当前 attempt 已完成的 before 阶段交互，防止断点恢复重复挂起
    for app in approvals {
        if app.interaction_phase == "before"
            && matches!(app.status.as_str(), "approved" | "submitted" | "continued")
            && let Some(entry) = nodes.get_mut(&app.node_id)
            && entry.attempt == app.node_attempt
        {
            entry.before_satisfied = true;
        }
    }

    let runtime_breakpoints: RuntimeBreakpoints =
        serde_json::from_value(run.runtime_breakpoints.clone()).unwrap_or_default();
    let manual_jump_count = variables
        .get("_manual_jump_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let manager_interventions = variables
        .get("_manager_interventions")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let manager_completion_done = variables
        .get("_manager_completion_approved")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let artifacts_json = variables
        .get("_artifacts_json")
        .and_then(|v| v.as_object())
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();

    let mut edge_activated = HashMap::new();
    for (idx, edge) in edges.iter().enumerate() {
        if let Some(src) = nodes.get(&edge.source) {
            match src.status {
                NodeRunStatus::Succeeded | NodeRunStatus::Failed => {
                    if let Some(rd) = &src.route_decision {
                        edge_activated.insert(idx, rd.selected_targets.contains(&edge.target));
                    } else {
                        let out_edges: Vec<&EdgeSpec> =
                            edges.iter().filter(|e| e.source == edge.source).collect();
                        let routes = src
                            .gate_result
                            .as_ref()
                            .map_or(&[][..], |g| g.route.as_slice());
                        let selected = select_outgoing_edges(
                            &out_edges,
                            src.status == NodeRunStatus::Succeeded,
                            routes,
                            &artifacts_json,
                        );
                        let is_active = out_edges
                            .iter()
                            .enumerate()
                            .any(|(pos, e)| e.target == edge.target && selected.contains(&pos));
                        edge_activated.insert(idx, is_active);
                    }
                }
                NodeRunStatus::Skipped | NodeRunStatus::Cancelled => {
                    edge_activated.insert(idx, false);
                }
                _ => {}
            }
        }
    }

    RunRuntimeState {
        variables,
        usage_totals,
        nodes,
        edge_activated,
        artifacts_json,
        total_steps,
        runtime_breakpoints,
        manual_jump_count,
        manager_interventions,
        manager_completion_done,
    }
}

/// 将已完成节点输出同步至共享运行期变量（严格执行密钥脱敏）。
pub fn record_node_outputs_in_vars(
    variables: &mut BTreeMap<String, Value>,
    node_id: &str,
    outputs: &BTreeMap<String, Value>,
    promoted: &BTreeMap<String, Value>,
) {
    let mut node_map = Map::new();
    for (k, v) in outputs {
        node_map.insert(k.clone(), redact_json_value(v));
    }
    let nodes_slot = variables
        .entry("nodes".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(map) = nodes_slot {
        map.insert(node_id.to_string(), Value::Object(node_map));
    }

    for (k, v) in promoted {
        variables.insert(k.clone(), redact_json_value(v));
    }
}

/// 生成供 `finally_nodes` 消费的 `_workflow_history` 与 `_workflow_stats`。
pub fn inject_finally_summary(
    variables: &mut BTreeMap<String, Value>,
    ir: &WorkflowIr,
    nodes: &HashMap<String, NodeTracker>,
    final_status: NodeRunStatus,
    usage: &TokenUsage,
) {
    let history: Vec<Value> = ir
        .nodes
        .iter()
        .map(|n| {
            let t = nodes.get(&n.id);
            json!({
                "node_id": n.id,
                "title": n.title,
                "status": t.map_or("pending", |x| x.status.as_str()),
                "attempts": t.map_or(0, |x| x.attempt),
                "rework_count": t.map_or(0, |x| x.rework_count),
                "error": t.and_then(|x| x.error.clone()),
            })
        })
        .collect();

    variables.insert("_workflow_status".to_string(), json!(final_status.as_str()));
    variables.insert("_workflow_history".to_string(), Value::Array(history));
    variables.insert(
        "_workflow_stats".to_string(),
        json!({
            "node_count": ir.nodes.len(),
            "usage": usage,
        }),
    );
}

/// 统一持久化 `node_runs` 记录，避免多处调用重复样板代码。
#[allow(clippy::too_many_arguments)]
pub async fn persist_node_run_full(
    storage: &PgStorage,
    run_id: Uuid,
    node_id: &str,
    attempt: i32,
    rework_count: i32,
    status: NodeRunStatus,
    is_finally: bool,
    interaction_phase: Option<&str>,
    git_head_sha: Option<&str>,
    outputs: &BTreeMap<String, Value>,
    gate_result: Option<&GateResult>,
    route_decision: Option<&RouteDecision>,
    usage: &TokenUsage,
    error: Option<&str>,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
) -> Result<(), EngineError> {
    storage
        .runs()
        .upsert_node_run(
            run_id,
            node_id,
            attempt,
            rework_count,
            status,
            is_finally,
            Some(status.as_str()),
            interaction_phase,
            git_head_sha,
            &redact_json_value(&json!(outputs)),
            gate_result.map(|g| json!(g)).as_ref(),
            route_decision.map(|r| json!(r)).as_ref(),
            &json!(usage),
            error,
            started_at,
            finished_at,
        )
        .await?;
    Ok(())
}

/// 兼容简版持久化 `node_runs` 封装（无特定交互阶段与 Git SHA 时使用）。
#[allow(clippy::too_many_arguments)]
pub async fn persist_node_run(
    storage: &PgStorage,
    run_id: Uuid,
    node_id: &str,
    attempt: i32,
    rework_count: i32,
    status: NodeRunStatus,
    is_finally: bool,
    outputs: &BTreeMap<String, Value>,
    gate_result: Option<&GateResult>,
    route_decision: Option<&RouteDecision>,
    usage: &TokenUsage,
    error: Option<&str>,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
) -> Result<(), EngineError> {
    persist_node_run_full(
        storage,
        run_id,
        node_id,
        attempt,
        rework_count,
        status,
        is_finally,
        None,
        None,
        outputs,
        gate_result,
        route_decision,
        usage,
        error,
        started_at,
        finished_at,
    )
    .await
}

/// 统一发送生命周期与控制事件。
pub async fn emit_flow_event(
    storage: &PgStorage,
    run_id: Uuid,
    node_id: Option<&str>,
    category: FlowEventCategory,
    event_type: &str,
    payload: Value,
) {
    let _ = storage
        .event_bus()
        .publish(&FlowEvent::new(
            run_id,
            node_id.map(ToString::to_string),
            category,
            event_type,
            payload,
        ))
        .await;
}

/// 按当前 Worker 与租约代次围栏更新运行时变量与用量；若围栏失效则返回让出执行权的 `EngineOutcome`。
pub async fn persist_fenced_runtime_vars(
    engine: &crate::WorkflowEngine,
    run: &RunRow,
    state: &RunRuntimeState,
) -> Result<Option<crate::EngineOutcome>, EngineError> {
    let vars_json = redact_json_value(&json!(state.variables));
    let usage_json = json!(state.usage_totals);
    if !engine
        .storage()
        .runs()
        .update_runtime_vars_fenced(
            run.id,
            &engine.config().worker_id,
            run.execution_generation,
            &vars_json,
            &usage_json,
        )
        .await?
    {
        return Ok(Some(crate::EngineOutcome {
            status: flow_protocol::RunStatus::Running,
            usage: state.usage_totals.clone(),
            error: Some("租约围栏失效，安全让出执行权".to_string()),
        }));
    }
    Ok(None)
}

/// 为当前节点注入 `human_input` 与 `guidance` 局部执行作用域。
pub(crate) fn build_node_exec_vars(
    node_id: &str,
    global_vars: &BTreeMap<String, Value>,
) -> BTreeMap<String, Value> {
    let mut vars = global_vars.clone();
    if let Some(input_val) = global_vars.get("_node_inputs").and_then(|v| v.get(node_id)) {
        vars.insert("human_input".to_string(), input_val.clone());
    }
    if let Some(guide_val) = global_vars.get("_guidance").and_then(|v| v.get(node_id)) {
        vars.insert("guidance".to_string(), guide_val.clone());
    }
    vars
}

/// 合并返工驳回明细与人工审批引导补充到节点提示词中。
pub(crate) fn build_prompt_with_feedback(
    node_id: &str,
    base_prompt: &str,
    scope_vars: &BTreeMap<String, Value>,
) -> String {
    let mut parts = vec![base_prompt.to_string()];
    if let Some(rework_obj) = scope_vars.get("_rework").and_then(|v| v.get(node_id))
        && let Some(reason) = rework_obj.get("reason").and_then(|r| r.as_str())
    {
        let findings = rework_obj
            .get("findings")
            .and_then(|f| serde_json::to_string_pretty(f).ok())
            .unwrap_or_else(|| "[]".to_string());
        parts.push(format!(
            "# 返工要求（须优先修复）\n驳回原因: {reason}\n问题明细:\n{findings}"
        ));
    }
    if let Some(guide) = scope_vars
        .get("_guidance")
        .and_then(|v| v.get(node_id))
        .and_then(|v| v.as_str())
    {
        parts.push(format!("# 人工审批引导补充\n{guide}"));
    }
    parts.join("\n\n")
}
