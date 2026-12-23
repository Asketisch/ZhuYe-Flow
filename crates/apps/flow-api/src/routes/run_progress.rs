#![deny(warnings)]
//! 默认大节点进度聚合、单节点多轮下钻详情（含 Agent 结构化轨迹）与运行中引导 API。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use flow_protocol::{
    AgentTraceItem, AgentTraceKind, ChildRunSummary, FlowEventCategory, GateResult, GateSummary,
    MacroNodeProgress, NodeContextReceipt, NodeKind, NodePhaseTiming, NodeRunStatus, NodeSpec,
    RunProgressOverview, RunSandboxSummary, RunStatus, TokenUsage, WorkflowSnapshot,
};
use flow_storage::RunEventRow;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::routes::runs::load_authorized_run;

#[derive(Deserialize)]
pub struct NodeDetailQuery {
    pub attempt: Option<i32>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct SteerNodeReq {
    pub content: String,
}

fn parse_node_status(raw: &str) -> NodeRunStatus {
    match raw {
        "running" => NodeRunStatus::Running,
        "paused" => NodeRunStatus::Paused,
        "waiting_input" => NodeRunStatus::WaitingInput,
        "waiting_approval" => NodeRunStatus::WaitingApproval,
        "succeeded" => NodeRunStatus::Succeeded,
        "failed" => NodeRunStatus::Failed,
        "skipped" => NodeRunStatus::Skipped,
        "reworked" => NodeRunStatus::Reworked,
        "cancelled" => NodeRunStatus::Cancelled,
        _ => NodeRunStatus::Pending,
    }
}

fn parse_run_status(raw: &str) -> RunStatus {
    match raw {
        "running" => RunStatus::Running,
        "paused" => RunStatus::Paused,
        "waiting_input" => RunStatus::WaitingInput,
        "waiting_approval" => RunStatus::WaitingApproval,
        "succeeded" => RunStatus::Succeeded,
        "failed" => RunStatus::Failed,
        "cancelled" => RunStatus::Cancelled,
        _ => RunStatus::Queued,
    }
}

fn node_kind_labels(node: &NodeSpec) -> (&'static str, Option<String>) {
    match &node.kind {
        NodeKind::Task { executor } => ("task", Some(executor.clone())),
        NodeKind::Agent { role_ref, harness, model, .. } => {
            let sub = model
                .clone()
                .or_else(|| role_ref.clone())
                .or_else(|| harness.clone());
            ("agent", sub)
        }
        NodeKind::Approval { .. } => ("approval", None),
        NodeKind::SubFlow { workflow_ref, .. } => ("sub_flow", Some(workflow_ref.clone())),
        NodeKind::Join => ("join", None),
    }
}

/// 返回整条 Run 的大节点进度总览（无论是否启用管理 Agent 均可直接作为控制台默认视图）。
pub async fn get_run_progress(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(run_id): Path<Uuid>,
) -> Result<Json<RunProgressOverview>, ApiError> {
    let run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let snapshot: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("解析工作流快照失败: {e}")))?;
    let node_runs = state.storage.runs().list_node_runs(run_id).await?;
    let artifacts = state.storage.artifacts().list_for_run(run_id, false).await?;
    let event_counts = state.storage.runs().count_events_by_node(run_id).await?;
    let steer_counts = state.storage.node_steers().count_for_run(run_id).await?;
    let child_runs = state.storage.runs().list_child_runs(run_id).await?;
    let sandbox = state.storage.sandboxes().get_for_run(run_id).await?;

    let mut runs_by_node: BTreeMap<String, Vec<&flow_storage::NodeRunRow>> = BTreeMap::new();
    for nr in &node_runs {
        runs_by_node.entry(nr.node_id.clone()).or_default().push(nr);
    }

    let mut art_counts: BTreeMap<String, usize> = BTreeMap::new();
    for a in &artifacts {
        if !a.is_stale {
            *art_counts.entry(a.node_id.clone()).or_default() += 1;
        }
    }

    let mut usage_totals = TokenUsage::default();
    let mut usage_by_model: BTreeMap<String, TokenUsage> = BTreeMap::new();
    for nr in &node_runs {
        if let Ok(u) = serde_json::from_value::<TokenUsage>(nr.usage.clone()) {
            usage_totals.add_assign(&u);
            if !u.model.is_empty() || !u.provider.is_empty() {
                let key = format!("{}:{}", u.provider, u.model);
                usage_by_model.entry(key).or_default().add_assign(&u);
            }
        }
    }

    let build_macro = |spec: &NodeSpec, is_finally: bool| -> MacroNodeProgress {
        let (kind, subtitle) = node_kind_labels(spec);
        let attempts = runs_by_node.get(&spec.id).cloned().unwrap_or_default();
        let latest = attempts.last().copied();
        let mut node_usage = TokenUsage::default();
        let mut max_rework = 0;
        let mut total_dur = 0u64;
        for a in &attempts {
            max_rework = max_rework.max(a.rework_count);
            if let Ok(u) = serde_json::from_value::<TokenUsage>(a.usage.clone()) {
                node_usage.add_assign(&u);
            }
            if let Some(d) = a.duration_ms.filter(|d| *d >= 0) {
                total_dur += d as u64;
            }
        }
        let status = latest
            .map_or(NodeRunStatus::Pending, |l| parse_node_status(&l.status));
        let phase_timings: Vec<NodePhaseTiming> = latest
            .and_then(|l| serde_json::from_value(l.phase_timings.clone()).ok())
            .unwrap_or_default();
        let gate_summary = latest
            .and_then(|l| l.gate_result.as_ref())
            .and_then(|g| serde_json::from_value::<GateResult>(g.clone()).ok())
            .map(|g| {
                let failed = g.findings.len();
                GateSummary {
                    total: failed.max(1),
                    passed: usize::from(failed == 0),
                    failed,
                    decision: Some(format!("{:?}", g.decision).to_lowercase()),
                }
            });
        let (ev_cnt, tool_cnt) = event_counts.get(&spec.id).copied().unwrap_or((0, 0));
        let child_run = if matches!(spec.kind, NodeKind::SubFlow { .. }) {
            child_runs.first().map(|c| ChildRunSummary {
                run_id: c.id,
                workflow_id: c.workflow_id,
                status: parse_run_status(&c.status),
                total_nodes: 0,
                completed_nodes: 0,
                usage: serde_json::from_value(c.usage_totals.clone()).unwrap_or_default(),
            })
        } else {
            None
        };
        MacroNodeProgress {
            node_id: spec.id.clone(),
            title: spec.title.clone(),
            kind: kind.to_string(),
            subtitle,
            is_finally,
            enabled: spec.enabled,
            status,
            attempt_count: attempts.len() as i32,
            latest_attempt: latest.map_or(0, |l| l.attempt),
            rework_count: max_rework,
            duration_ms: if total_dur > 0 { Some(total_dur) } else { latest.and_then(|l| l.duration_ms.map(|d| d.max(0) as u64)) },
            phase_timings,
            usage: node_usage,
            current_activity: latest.and_then(|l| l.current_activity.clone()),
            latest_error: latest.and_then(|l| l.error.clone()),
            failure_reason: latest.and_then(|l| l.failure_reason.clone()),
            gate_summary,
            artifact_count: art_counts.get(&spec.id).copied().unwrap_or(0),
            event_count: ev_cnt,
            tool_call_count: tool_cnt,
            steers_count: steer_counts.get(&spec.id).copied().unwrap_or(0),
            child_run,
            sandbox_id: latest.and_then(|l| l.sandbox_id),
            container_name: latest.and_then(|l| l.container_name.clone()),
            started_at: attempts.first().and_then(|a| a.started_at),
            finished_at: latest.and_then(|l| l.finished_at),
        }
    };

    let nodes: Vec<MacroNodeProgress> = snapshot
        .workflow
        .nodes
        .iter()
        .map(|s| build_macro(s, false))
        .collect();
    let finally_nodes: Vec<MacroNodeProgress> = snapshot
        .workflow
        .finally_nodes
        .iter()
        .map(|s| build_macro(s, true))
        .collect();

    let total_nodes = nodes.iter().filter(|n| n.enabled).count();
    let completed_nodes = nodes
        .iter()
        .filter(|n| n.enabled && matches!(n.status, NodeRunStatus::Succeeded | NodeRunStatus::Skipped))
        .count();
    let running_nodes = nodes.iter().filter(|n| n.status == NodeRunStatus::Running).count();
    let waiting_nodes = nodes
        .iter()
        .filter(|n| matches!(n.status, NodeRunStatus::Paused | NodeRunStatus::WaitingInput | NodeRunStatus::WaitingApproval))
        .count();
    let failed_nodes = nodes.iter().filter(|n| n.status == NodeRunStatus::Failed).count();
    let skipped_nodes = nodes.iter().filter(|n| n.status == NodeRunStatus::Skipped).count();
    let active_node_ids: Vec<String> = nodes
        .iter()
        .chain(finally_nodes.iter())
        .filter(|n| matches!(n.status, NodeRunStatus::Running | NodeRunStatus::WaitingApproval | NodeRunStatus::WaitingInput | NodeRunStatus::Paused))
        .map(|n| n.node_id.clone())
        .collect();
    let progress_pct = (completed_nodes * 100)
        .checked_div(total_nodes)
        .map_or(0, |p| p.min(100) as u8);
    let elapsed_ms = run.started_at.map(|st| {
        let end = run.finished_at.unwrap_or_else(chrono::Utc::now);
        end.signed_duration_since(st).num_milliseconds().max(0) as u64
    });

    let sandbox_summary = match sandbox {
        Some(s) => {
            let meta = state.storage.sandboxes().get_runtime_meta(s.id).await?;
            Some(RunSandboxSummary {
                id: s.id,
                name: s.name,
                mode: s.mode,
                driver: s.driver,
                status: s.status,
                image: s.image,
                container_name: s.container_name,
                health_status: meta.map(|m| m.health_status),
            })
        }
        None => None,
    };

    Ok(Json(RunProgressOverview {
        run_id,
        status: parse_run_status(&run.status),
        total_nodes,
        completed_nodes,
        running_nodes,
        waiting_nodes,
        failed_nodes,
        skipped_nodes,
        progress_pct,
        elapsed_ms,
        usage_totals,
        usage_by_model,
        active_node_ids,
        sandbox_summary,
        nodes,
        finally_nodes,
    }))
}

/// 返回指定大节点的全部尝试历史、产物、上下文回执、引导记录与结构化 Agent 轨迹。
pub async fn get_node_detail(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, node_id)): Path<(Uuid, String)>,
    Query(q): Query<NodeDetailQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _run = load_authorized_run(&state, &auth, run_id, RbacAction::ReadProject).await?;
    let all_attempts: Vec<_> = state
        .storage
        .runs()
        .list_node_runs(run_id)
        .await?
        .into_iter()
        .filter(|n| n.node_id == node_id)
        .collect();
    let artifacts: Vec<_> = state
        .storage
        .artifacts()
        .list_for_run(run_id, false)
        .await?
        .into_iter()
        .filter(|a| a.node_id == node_id)
        .collect();
    let events = state
        .storage
        .runs()
        .list_events_tail(run_id, Some(&node_id), q.attempt, q.limit.unwrap_or(400))
        .await?;
    let trace: Vec<AgentTraceItem> = events.iter().map(event_to_trace_item).collect();
    let steers = state.storage.node_steers().list_for_node(run_id, &node_id).await?;
    let receipt: Option<NodeContextReceipt> = all_attempts
        .iter()
        .rev()
        .find_map(|a| a.context_receipt.as_ref())
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    Ok(Json(serde_json::json!({
        "run_id": run_id,
        "node_id": node_id,
        "attempts": all_attempts,
        "artifacts": artifacts,
        "context_receipt": receipt,
        "steers": steers,
        "trace": trace,
    })))
}

/// 向运行中的节点注入引导指令（Steering），写入队列并广播唤醒信号。
pub async fn steer_run_node(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((run_id, node_id)): Path<(Uuid, String)>,
    Json(req): Json<SteerNodeReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let content = req.content.trim();
    if content.is_empty() {
        return Err(ApiError::BadRequest("引导内容不能为空".to_string()));
    }
    let _run = load_authorized_run(&state, &auth, run_id, RbacAction::TriggerAndOperateRun).await?;
    let latest_attempt = state
        .storage
        .runs()
        .list_node_runs(run_id)
        .await?
        .into_iter()
        .filter(|n| n.node_id == node_id)
        .map(|n| n.attempt)
        .max();
    let record = state
        .storage
        .node_steers()
        .enqueue(run_id, &node_id, latest_attempt, content, Some(auth.user_id))
        .await?;
    let _ = state.storage.event_bus().notify_node_steer(run_id, &node_id).await;
    let mut ev = flow_protocol::FlowEvent::new(
        run_id,
        Some(node_id),
        FlowEventCategory::Control,
        "node.steered",
        serde_json::json!({ "steer_id": record.id, "content": content, "by": auth.user_id }),
    );
    ev.attempt = latest_attempt;
    use flow_storage::EventBus;
    let _ = state.storage.event_bus().publish(&ev).await;
    Ok(Json(serde_json::json!(record)))
}

fn event_to_trace_item(ev: &RunEventRow) -> AgentTraceItem {
    let (kind, title, detail) = match ev.category.as_str() {
        "model" if ev.stream.as_deref() == Some("thinking") => (
            AgentTraceKind::Thinking,
            "模型推理".to_string(),
            ev.payload
                .get("delta")
                .or_else(|| ev.payload.get("text"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "model" => (
            AgentTraceKind::Message,
            "Agent 输出".to_string(),
            ev.payload
                .get("delta")
                .or_else(|| ev.payload.get("text"))
                .or_else(|| ev.payload.get("result"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "tool" if ev.event_type.contains("result") || ev.event_type.contains("end") => (
            AgentTraceKind::ToolResult,
            format!("工具结果 · {}", ev.event_type),
            ev.payload
                .get("output")
                .or_else(|| ev.payload.get("body_preview"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "tool" => (
            AgentTraceKind::ToolCall,
            ev.payload
                .get("tool_name")
                .or_else(|| ev.payload.get("name"))
                .and_then(|v| v.as_str())
                .map_or_else(
                    || format!("工具调用 · {}", ev.event_type),
                    |n| format!("工具调用 · {n}"),
                ),
            ev.payload
                .get("command")
                .or_else(|| ev.payload.get("url"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "control" if ev.event_type == "agent.verification_gate" => (
            AgentTraceKind::Gate,
            format!(
                "验证门禁 · {}",
                ev.payload.get("gate").and_then(|v| v.as_str()).unwrap_or("gate")
            ),
            ev.payload
                .get("stdout")
                .or_else(|| ev.payload.get("stderr"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "control" if ev.event_type == "node.steered" => (
            AgentTraceKind::Steer,
            "运行中引导".to_string(),
            ev.payload.get("content").and_then(|v| v.as_str()).map(ToString::to_string),
        ),
        "log" if ev.event_type == "shell.command_finished" => (
            AgentTraceKind::Command,
            ev.payload
                .get("command")
                .and_then(|v| v.as_str())
                .map_or_else(|| "Shell 命令".to_string(), |c| format!("$ {c}")),
            ev.payload
                .get("stdout")
                .or_else(|| ev.payload.get("stderr"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "log" if ev.stream.as_deref() == Some("stderr") => (
            AgentTraceKind::Error,
            ev.event_type.clone(),
            ev.payload
                .get("line")
                .or_else(|| ev.payload.get("message"))
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
        ),
        "lifecycle" => (AgentTraceKind::Phase, ev.event_type.clone(), None),
        _ => (
            AgentTraceKind::Log,
            ev.event_type.clone(),
            ev.payload.get("line").and_then(|v| v.as_str()).map(ToString::to_string),
        ),
    };
    AgentTraceItem {
        seq: ev.seq,
        attempt: ev.attempt,
        kind,
        event_type: ev.event_type.clone(),
        title,
        detail,
        stream: ev.stream.clone(),
        truncated: ev.truncated,
        full_output_uri: ev.full_output_uri.clone(),
        payload: ev.payload.clone(),
        created_at: ev.created_at,
    }
}
