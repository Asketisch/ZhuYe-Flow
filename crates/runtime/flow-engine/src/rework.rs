#![deny(warnings)]
//! 返工回退与前置节点跳转逻辑：拓扑校验、重置下游子图、清理过期变量、标旧产物与发射跳转事件。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use flow_domain::{
    cleanup_reset_subgraph_variables, compute_rework_reset_set, validate_jump_target,
};
use flow_nodes::ActiveSandbox;
use flow_nodes::git::run_git_in_sandbox;
use flow_protocol::{
    EdgeSpec, FlowEvent, FlowEventCategory, NodeRunStatus, PendingJumpSpec, TokenUsage, WorkflowIr,
    WorkspaceJumpPolicy,
};
use flow_storage::{EventBus, PgStorage};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::EngineError;
use crate::state::{RunRuntimeState, emit_flow_event};

/// 跳转触发来源：决定是否受 `max_reworks` 与 `allowed_jump_targets` 限制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpTriggerSource {
    /// Agent 门禁或确定性门禁自动触发返工（受 `max_reworks` 与白名单约束）。
    AutoGate,
    /// 人工交互显式发起的前置节点跳转（不受 `max_reworks` 阻断）。
    Human,
    /// 工作流管理 Agent 发起的故障恢复或终态返工跳转（受 `max_interventions` 预算约束）。
    Manager,
}

/// 节点前置跳转附加参数。
#[derive(Debug, Clone, Default)]
pub struct JumpRequestOptions {
    pub source: Option<JumpTriggerSource>,
    pub feedback: Option<String>,
    pub inputs: BTreeMap<String, Value>,
    pub variables_patch: BTreeMap<String, Value>,
    pub workspace_policy: WorkspaceJumpPolicy,
    pub actor_user_id: Option<Uuid>,
}

/// 触发回退至指定上游目标节点（兼容旧签名，按自动返工策略校验）。
#[allow(clippy::too_many_arguments)]
pub async fn trigger_rework(
    storage: &PgStorage,
    run_id: Uuid,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    source_node_id: &str,
    target_node_id: &str,
    reason: &str,
    findings_json: Value,
) -> Result<(), EngineError> {
    let _ = trigger_jump_back(
        storage,
        run_id,
        ir,
        edges,
        state,
        source_node_id,
        target_node_id,
        reason,
        findings_json,
        JumpRequestOptions {
            source: Some(JumpTriggerSource::AutoGate),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

/// 统一执行前置节点跳转：校验拓扑祖先、清理脏数据、标旧产物并持久化回跳历史。
#[allow(clippy::too_many_arguments)]
pub async fn trigger_jump_back(
    storage: &PgStorage,
    run_id: Uuid,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    source_node_id: &str,
    target_node_id: &str,
    reason: &str,
    findings_json: Value,
    opts: JumpRequestOptions,
) -> Result<Vec<String>, EngineError> {
    let trigger_source = opts.source.unwrap_or(JumpTriggerSource::AutoGate);
    validate_jump_target(
        ir,
        source_node_id,
        target_node_id,
        trigger_source == JumpTriggerSource::AutoGate,
    )
    .map_err(|e| EngineError::Domain(e.to_string()))?;

    let target_spec = ir
        .nodes
        .iter()
        .find(|n| n.id == target_node_id)
        .ok_or_else(|| {
            EngineError::Domain(format!(
                "跳转目标节点 `{target_node_id}` 不存在于工作流定义中"
            ))
        })?;

    let reset_set = compute_rework_reset_set(ir, target_node_id);
    if reset_set.is_empty() {
        return Err(EngineError::Domain(format!(
            "无法计算从 `{target_node_id}` 出发的回跳重置范围"
        )));
    }

    let cur_rework = state
        .nodes
        .get(target_node_id)
        .map_or(0, |t| t.rework_count);
    if trigger_source == JumpTriggerSource::AutoGate {
        let source_policy_max = ir
            .nodes
            .iter()
            .find(|n| n.id == source_node_id)
            .map_or(0, |n| n.policy.max_reworks);
        let configured_limit = source_policy_max.max(target_spec.policy.max_reworks);
        let effective_limit = if configured_limit == 0 {
            3
        } else {
            configured_limit
        } as i32;
        if cur_rework >= effective_limit {
            return Err(EngineError::Domain(format!(
                "节点 `{target_node_id}` 自动返工次数已达上限（{cur_rework}/{effective_limit}），终止返工避免死循环"
            )));
        }
    } else if trigger_source == JumpTriggerSource::Human {
        state.manual_jump_count += 1;
        state.variables.insert(
            "_manual_jump_count".to_string(),
            json!(state.manual_jump_count),
        );
    }

    let reset_ids: Vec<String> = reset_set.iter().cloned().collect();
    let mut cancel_nodes = reset_ids.clone();
    if !cancel_nodes.iter().any(|n| n == source_node_id) {
        cancel_nodes.push(source_node_id.to_string());
    }

    storage
        .runs()
        .mark_nodes_reworked(run_id, &reset_ids)
        .await?;
    storage
        .artifacts()
        .mark_stale_for_nodes(run_id, &reset_ids)
        .await?;
    storage
        .approvals()
        .cancel_pending_for_nodes(run_id, &cancel_nodes)
        .await?;

    // 清理状态内过期节点输出、JSON 产物缓存与过时引导变量
    cleanup_reset_subgraph_variables(&mut state.variables, ir, &reset_set);
    let mut stale_art_names: BTreeSet<&str> = BTreeSet::new();
    for node in &ir.nodes {
        if reset_set.contains(&node.id) {
            for art in &node.artifact_outputs {
                stale_art_names.insert(art.name.as_str());
            }
        }
    }
    for name in stale_art_names {
        state.artifacts_json.remove(name);
    }

    for nid in &reset_ids {
        if let Some(tracker) = state.nodes.get_mut(nid) {
            if trigger_source == JumpTriggerSource::AutoGate && nid == target_node_id {
                tracker.rework_count += 1;
            }
            tracker.status = NodeRunStatus::Pending;
            tracker.attempt_reserved = false;
            tracker.before_satisfied = false;
            tracker.interaction_phase = None;
            tracker.usage = TokenUsage::default();
            tracker.git_head_sha = None;
            tracker.outputs.clear();
            tracker.gate_result = None;
            tracker.route_decision = None;
            tracker.error = None;
        }
    }

    // 仅清除由被重置子图内部发出的出边激活快照，保留子图上游边界的既已激活状态
    for (idx, edge) in edges.iter().enumerate() {
        if reset_set.contains(&edge.source) {
            state.edge_activated.remove(&idx);
        }
    }

    for (k, v) in opts.variables_patch {
        state.variables.insert(k, v);
    }
    if let Some(fb) = opts
        .feedback
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        state
            .variables
            .insert("human_guidance".to_string(), json!(fb));
        let g_slot = state
            .variables
            .entry("_guidance".to_string())
            .or_insert_with(|| json!({}));
        if let Value::Object(gmap) = g_slot {
            gmap.insert(target_node_id.to_string(), json!(fb));
        }
    }
    if !opts.inputs.is_empty() {
        let i_slot = state
            .variables
            .entry("_node_inputs".to_string())
            .or_insert_with(|| json!({}));
        if let Value::Object(imap) = i_slot {
            imap.insert(target_node_id.to_string(), json!(opts.inputs));
        }
    }

    let rework_slot = state
        .variables
        .entry("_rework".to_string())
        .or_insert_with(|| json!({}));
    if let Value::Object(map) = rework_slot {
        map.insert(
            target_node_id.to_string(),
            json!({
                "from_node": source_node_id,
                "reason": reason,
                "findings": findings_json,
                "rework_count": state.nodes.get(target_node_id).map_or(0, |t| t.rework_count),
                "manual": trigger_source == JumpTriggerSource::Human,
            }),
        );
    }
    state
        .variables
        .insert("rework_reason".to_string(), json!(reason));
    state
        .variables
        .insert("rework_findings".to_string(), findings_json);

    let trigger_label = match trigger_source {
        JumpTriggerSource::Human => "human",
        JumpTriggerSource::Manager => "manager",
        JumpTriggerSource::AutoGate => "auto_gate",
    };
    let history_entry = json!({
        "source": trigger_label,
        "from_node": source_node_id,
        "target_node": target_node_id,
        "reason": reason,
        "workspace_policy": opts.workspace_policy.as_str(),
        "actor_user_id": opts.actor_user_id,
        "at": Utc::now(),
    });
    let h_slot = state
        .variables
        .entry("_jump_history".to_string())
        .or_insert_with(|| json!([]));
    if let Value::Array(arr) = h_slot {
        arr.push(history_entry);
    }

    let bus = storage.event_bus();
    let payload = json!({
        "source_node": source_node_id,
        "target_node": target_node_id,
        "reset_nodes": reset_ids,
        "reason": reason,
        "trigger": trigger_label,
    });
    for ev_type in ["node.rework_triggered", "node.jumped_back"] {
        let _ = bus
            .publish(&FlowEvent::new(
                run_id,
                Some(source_node_id.to_string()),
                FlowEventCategory::Control,
                ev_type,
                payload.clone(),
            ))
            .await;
    }

    Ok(reset_ids)
}

/// 消费 Run 上登记的异步回跳指令（`pending_jump`），必要时写入 Git 回滚请求并执行子图重置。
#[allow(clippy::too_many_arguments)]
pub async fn consume_pending_jump(
    storage: &PgStorage,
    run_id: Uuid,
    ir: &WorkflowIr,
    edges: &[EdgeSpec],
    state: &mut RunRuntimeState,
    pj: PendingJumpSpec,
) -> Result<(), EngineError> {
    let source_node = pj
        .from_node_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(pj.target_node_id.as_str())
        .to_string();

    let mut rollback_sha: Option<String> = None;
    if pj.workspace_policy == WorkspaceJumpPolicy::RollbackGit {
        rollback_sha = state
            .nodes
            .get(&pj.target_node_id)
            .and_then(|t| t.git_head_sha.clone());
        if rollback_sha.is_none()
            && let Ok(rows) = storage.runs().list_node_runs(run_id).await
        {
            rollback_sha = rows
                .into_iter()
                .rev()
                .find(|r| {
                    r.node_id == pj.target_node_id && !r.is_finally && r.git_head_sha.is_some()
                })
                .and_then(|r| r.git_head_sha);
        }
    }

    let reason = if pj.reason.trim().is_empty() {
        "人工请求跳转到前置节点".to_string()
    } else {
        pj.reason.clone()
    };

    trigger_jump_back(
        storage,
        run_id,
        ir,
        edges,
        state,
        &source_node,
        &pj.target_node_id,
        &reason,
        json!([]),
        JumpRequestOptions {
            source: Some(JumpTriggerSource::Human),
            feedback: pj.feedback,
            inputs: pj.inputs,
            variables_patch: pj.variables_patch,
            workspace_policy: pj.workspace_policy,
            actor_user_id: pj.requested_by,
        },
    )
    .await?;

    if let Some(sha) = rollback_sha {
        state.variables.insert(
            "_pending_git_rollback".to_string(),
            json!({
                "target_node_id": pj.target_node_id,
                "git_head_sha": sha,
            }),
        );
    }

    storage.runs().clear_pending_jump(run_id).await?;
    let _ = storage
        .runs()
        .request_pause_with_mode(run_id, false, flow_protocol::PauseMode::AfterCurrent)
        .await;
    Ok(())
}

/// 若跳转选择了 `rollback_git` 策略，先 `git stash` 备份未提交变更，再安全回滚到目标节点的基准提交。
pub async fn apply_pending_git_rollback_if_needed(
    storage: &PgStorage,
    run_id: Uuid,
    state: &mut RunRuntimeState,
    workspace_dir: &Path,
    sandbox: &ActiveSandbox,
    decrypted_env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<(), EngineError> {
    let Some(pending) = state.variables.remove("_pending_git_rollback") else {
        return Ok(());
    };
    let Some(sha) = pending.get("git_head_sha").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    if !workspace_dir.join(".git").exists() {
        return Ok(());
    }
    let scratch_dir = workspace_dir.join(".zhuye_flow_scratch").join("git_jump");
    let _ = tokio::fs::create_dir_all(&scratch_dir).await;
    let timeout = Duration::from_secs(60);

    // 修复原因：先写入 `.git/info/exclude` 排除运行期 `.zhuye_flow_scratch/`，再执行 `git status` 与
    // `git stash push -u`（不传否定 pathspec，避免 Git 在 `.zhuye_flow_scratch` 已被忽略时报错中止）。
    // 若 stash 失败则禁止 `reset --hard` 以保护未提交修改。
    flow_nodes::git::ensure_scratch_excluded(workspace_dir);
    let stash_msg = format!("zhuye-flow-pre-jump-{}", Utc::now().timestamp());
    let (st_code, st_out, st_err) = run_git_in_sandbox(
        &["status", "--porcelain"],
        workspace_dir,
        &scratch_dir,
        sandbox,
        decrypted_env,
        timeout,
        cancel,
    )
    .await
    .map_err(|e| EngineError::Execution(format!("检查 Git 工作区状态失败: {e}")))?;
    if st_code != 0 {
        return Err(EngineError::Execution(format!(
            "检查 Git 工作区状态失败（exit={st_code}），已中止 reset --hard 以保护工作区: {}",
            st_err.trim()
        )));
    }
    if !st_out.trim().is_empty() {
        let (stash_code, _, stash_err) = run_git_in_sandbox(
            &["stash", "push", "-u", "-m", &stash_msg],
            workspace_dir,
            &scratch_dir,
            sandbox,
            decrypted_env,
            timeout,
            cancel,
        )
        .await
        .map_err(|e| {
            EngineError::Execution(format!("回滚前备份未提交变更（git stash）失败: {e}"))
        })?;
        if stash_code != 0 {
            return Err(EngineError::Execution(format!(
                "回滚前备份工作区变更失败，已中止 reset --hard 以保护未提交修改: {}",
                stash_err.trim()
            )));
        }
    }

    let (code, _, stderr) = run_git_in_sandbox(
        &["reset", "--hard", sha],
        workspace_dir,
        &scratch_dir,
        sandbox,
        decrypted_env,
        timeout,
        cancel,
    )
    .await
    .map_err(|e| EngineError::Execution(format!("Git 回滚失败: {e}")))?;
    if code != 0 {
        return Err(EngineError::Execution(format!(
            "回滚工作区至提交 `{sha}` 失败: {}",
            stderr.trim()
        )));
    }

    emit_flow_event(
        storage,
        run_id,
        pending.get("target_node_id").and_then(|v| v.as_str()),
        FlowEventCategory::Tool,
        "git.workspace_rolled_back",
        json!({
            "git_head_sha": sha,
            "stash_message": stash_msg,
        }),
    )
    .await;
    Ok(())
}
