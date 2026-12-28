//! P1–P2 执行面增强原语：快照体积守卫、Pin Data 短路命中、检查点落盘与路由角色指纹漂移拦截。

use std::collections::BTreeMap;

use flow_domain::{
    compute_routing_role_fingerprints, detect_routing_role_drift, hash_checkpoint_state,
};
use flow_protocol::WorkflowIr;
use flow_storage::{ArtifactBlobStore, PgStorage};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::EngineError;

/// 断点/暂停快照允许内联写入 PostgreSQL 的最大字节阈值（超过自动外置 Blob）。
pub const MAX_INLINE_SNAPSHOT_BYTES: usize = 64 * 1024;

/// 守卫状态载荷体积：低于阈值直接返回原 JSON；超出阈值自动落盘 `ArtifactBlobStore` 并返回引用对象。
pub async fn guard_snapshot_size(
    blob_store: &dyn ArtifactBlobStore,
    run_id: Uuid,
    label: &str,
    payload: &Value,
) -> Result<Value, EngineError> {
    let encoded = serde_json::to_vec(payload)
        .map_err(|e| EngineError::Execution(format!("快照序列化失败: {e}")))?;
    if encoded.len() <= MAX_INLINE_SNAPSHOT_BYTES {
        return Ok(payload.clone());
    }
    let rel_path = format!("snapshots/{label}.json");
    let (uri, digest) = blob_store.put_bytes(run_id, &rel_path, &encoded).await?;
    Ok(json!({
        "__blob_ref__": true,
        "storage_uri": uri,
        "sha256": digest,
        "size_bytes": encoded.len(),
    }))
}

/// 若调试运行传入了某节点的 Pin 输出，直接返回该载荷用于短路跳过执行器与沙箱。
pub fn lookup_pinned_output(
    pinned_outputs: &BTreeMap<String, Value>,
    node_id: &str,
) -> Option<Value> {
    pinned_outputs.get(node_id).cloned()
}

/// 从 `run.inputs.__debug_pinned__` 提取当前节点的 Pin 输出载荷（无调试标记时返回 `None`）。
pub fn extract_pinned_output_for_node(run_inputs: &Value, node_id: &str) -> Option<Value> {
    let map = run_inputs.get("__debug_pinned__")?.as_object()?;
    let pinned: BTreeMap<String, Value> = map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    lookup_pinned_output(&pinned, node_id)
}

/// 若当前节点命中 Pin Data 调试输出，发送 `node.pin_replayed` 事件并返回短路成功结果（跳过执行器与沙箱）。
pub async fn try_build_pinned_outcome(
    engine: &crate::WorkflowEngine,
    run_id: Uuid,
    node_id: &str,
    run_inputs: &Value,
    promoted: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
) -> Option<crate::node_exec::SingleNodeOutcome> {
    let pinned = extract_pinned_output_for_node(run_inputs, node_id)?;
    crate::state::emit_flow_event(
        engine.storage(),
        run_id,
        Some(node_id),
        flow_protocol::FlowEventCategory::Lifecycle,
        "node.pin_replayed",
        json!({ "node_id": node_id, "is_replaying": true }),
    )
    .await;
    let outputs = match pinned {
        Value::Object(map) => map.into_iter().collect(),
        other => {
            let mut m = BTreeMap::new();
            m.insert("output".to_string(), other);
            m
        }
    };
    Some(crate::node_exec::SingleNodeOutcome {
        status: flow_protocol::NodeRunStatus::Succeeded,
        outputs,
        promoted,
        gate_result: Some(flow_protocol::GateResult {
            decision: flow_protocol::GateDecision::Pass,
            reason: "命中 Pin Data 调试输出短路".to_string(),
            ..Default::default()
        }),
        usage: flow_protocol::TokenUsage::default(),
        error: None,
        artifacts_json: BTreeMap::new(),
        git_head_sha,
    })
}

/// 在 super-step 边界写入不可变检查点与去重状态 Blob 索引。
#[allow(clippy::too_many_arguments)]
pub async fn record_superstep_checkpoint(
    storage: &PgStorage,
    blob_store: &dyn ArtifactBlobStore,
    run_id: Uuid,
    parent_checkpoint_id: Option<Uuid>,
    step: i32,
    source: &str,
    node_id: Option<&str>,
    variables: &BTreeMap<String, Value>,
    completed_node_hashes: &Value,
) -> Result<Uuid, EngineError> {
    let vars_hash = hash_checkpoint_state(variables);
    let encoded = serde_json::to_vec(variables)
        .map_err(|e| EngineError::Execution(format!("检查点变量序列化失败: {e}")))?;
    let rel = format!("checkpoints/{vars_hash}.json");
    let (uri, _sha) = blob_store.put_bytes(run_id, &rel, &encoded).await?;
    storage
        .debug_pins()
        .upsert_state_blob(&vars_hash, &uri, encoded.len() as i64)
        .await?;
    let guarded_hashes = guard_snapshot_size(
        blob_store,
        run_id,
        &format!("cp-step-{step}"),
        completed_node_hashes,
    )
    .await?;
    let cp = storage
        .debug_pins()
        .append_checkpoint(
            run_id,
            parent_checkpoint_id,
            step,
            source,
            node_id,
            &vars_hash,
            &guarded_hashes,
            &json!({ "blob_uri": uri, "size_bytes": encoded.len() }),
        )
        .await?;
    Ok(cp.id)
}

/// 调度器波次收尾边界的 best-effort 检查点落盘（同时将 >64KB 大变量外置为 Blob 引用）。
pub async fn maybe_record_step_checkpoint(
    engine: &crate::WorkflowEngine,
    run_id: Uuid,
    variables: &BTreeMap<String, Value>,
    step: i32,
    completed_nodes: &std::collections::BTreeSet<String>,
) {
    let hashes: serde_json::Map<String, Value> = completed_nodes
        .iter()
        .map(|n| (n.clone(), json!("done")))
        .collect();
    if let Err(err) = record_superstep_checkpoint(
        engine.storage(),
        engine.storage().blob_store().as_ref(),
        run_id,
        None,
        step,
        "loop",
        None,
        variables,
        &Value::Object(hashes),
    )
    .await
    {
        tracing::debug!(run_id = %run_id, error = %err, "波次检查点落盘跳过");
    }
}

/// 校验局部重跑前带路由条件的节点是否发生角色定义漂移；若漂移则返回明确错误拒绝静默重放。
pub fn guard_routing_role_drift(
    ir: &WorkflowIr,
    snapshot_fps: &BTreeMap<String, String>,
    current_role_defs: &BTreeMap<String, String>,
) -> Result<(), EngineError> {
    if snapshot_fps.is_empty() {
        return Ok(());
    }
    let current = compute_routing_role_fingerprints(ir, current_role_defs);
    let drifted = detect_routing_role_drift(snapshot_fps, &current);
    if !drifted.is_empty() {
        return Err(EngineError::Domain(format!(
            "检测到路由节点关联角色定义已变更（{}），已阻止静默重放，请先刷新工作流或发起新 Run",
            drifted.join(", ")
        )));
    }
    Ok(())
}

/// 从调试 Run 的 `inputs` 中解析单节点调试目标与 Pin Data 覆盖表。
pub fn extract_debug_run_overrides(inputs: &Value) -> (Option<String>, BTreeMap<String, Value>) {
    let target = inputs
        .get("__debug_target_node__")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut pins = BTreeMap::new();
    if let Some(obj) = inputs.get("__debug_pinned__").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            pins.insert(k.clone(), v.clone());
        }
    }
    (target, pins)
}

/// 在单批次调度结束后收集已完成节点摘要并安全落盘检查点（失败仅告警，不中断主调度）。
pub async fn try_record_batch_checkpoint(
    storage: &PgStorage,
    blob_store: &dyn ArtifactBlobStore,
    run_id: Uuid,
    step: i32,
    node_id: Option<&str>,
    variables: &BTreeMap<String, Value>,
    completed_nodes: &BTreeMap<String, Value>,
) {
    let hashes = serde_json::to_value(completed_nodes).unwrap_or_else(|_| json!({}));
    if let Err(err) = record_superstep_checkpoint(
        storage,
        blob_store,
        run_id,
        None,
        step,
        "superstep",
        node_id,
        variables,
        &hashes,
    )
    .await
    {
        tracing::warn!(run_id = %run_id, step, error = %err, "写入 superstep 检查点失败");
    }
}

/// 调度入口准备：提取调试覆盖参数、读取检查点序号，并对分叉重放执行路由角色漂移拦截。
pub async fn prepare_run_roadmap_guards(
    storage: &PgStorage,
    run: &flow_storage::RunRow,
    snapshot: &flow_protocol::WorkflowSnapshot,
) -> Result<(Option<String>, BTreeMap<String, Value>, i32), EngineError> {
    let is_fork_replay = run.variables.get("__fork_source_run_id__").is_some();
    if is_fork_replay
        && let Ok(raw_fps) = storage
            .handoff_jobs()
            .get_run_role_fingerprints(run.id)
            .await
        && let Ok(saved_fps) = serde_json::from_value::<BTreeMap<String, String>>(raw_fps)
        && !saved_fps.is_empty()
    {
        let mut current_role_defs = BTreeMap::new();
        for role_row in storage.catalog().list_roles(run.project_id).await? {
            if let Ok(spec) =
                serde_json::from_value::<flow_protocol::AgentRoleSpec>(role_row.spec_json)
                && let Ok(s) = serde_json::to_string(&spec)
            {
                current_role_defs.insert(role_row.key, s);
            }
        }
        guard_routing_role_drift(&snapshot.workflow, &saved_fps, &current_role_defs)?;
    }
    let (target, pins) = extract_debug_run_overrides(&run.inputs);
    let step_seq = init_superstep_seq(storage, run.id).await;
    Ok((target, pins, step_seq))
}

/// 读取当前 Run 已落盘的最大 superstep 检查点序号。
pub async fn init_superstep_seq(storage: &PgStorage, run_id: Uuid) -> i32 {
    storage
        .debug_pins()
        .list_checkpoints(run_id)
        .await
        .ok()
        .and_then(|rows| rows.into_iter().map(|c| c.step).max())
        .unwrap_or(0)
}

/// 批末落盘检查点，并判定单节点调试目标是否已进入终态以提前终止调度循环。
pub async fn after_batch_checkpoint_and_debug_stop(
    engine: &crate::WorkflowEngine,
    run_id: Uuid,
    step: &mut i32,
    debug_target: Option<&str>,
    state: &crate::state::RunRuntimeState,
) -> bool {
    *step += 1;
    let done_map: BTreeMap<String, Value> = state
        .nodes
        .iter()
        .filter(|(_, t)| t.status == flow_protocol::NodeRunStatus::Succeeded)
        .map(|(k, t)| (k.clone(), json!(t.attempt)))
        .collect();
    try_record_batch_checkpoint(
        engine.storage(),
        engine.storage().blob_store().as_ref(),
        run_id,
        *step,
        debug_target,
        &state.variables,
        &done_map,
    )
    .await;
    debug_target.is_some_and(|target| {
        state.nodes.get(target).is_some_and(|t| {
            matches!(
                t.status,
                flow_protocol::NodeRunStatus::Succeeded
                    | flow_protocol::NodeRunStatus::Failed
                    | flow_protocol::NodeRunStatus::Cancelled
            )
        })
    })
}

/// 将 Pin Data 载荷包装为可直接短路落盘的节点成功结果（跳过执行器与沙箱）。
pub fn build_pinned_node_outcome(pin_val: Value) -> crate::node_exec::SingleNodeOutcome {
    let outputs: BTreeMap<String, Value> = match pin_val {
        Value::Object(map) => map.into_iter().collect(),
        other => {
            let mut m = BTreeMap::new();
            m.insert("result".to_string(), other);
            m
        }
    };
    crate::node_exec::SingleNodeOutcome {
        status: flow_protocol::NodeRunStatus::Succeeded,
        outputs,
        promoted: BTreeMap::new(),
        gate_result: None,
        usage: flow_protocol::TokenUsage::default(),
        error: None,
        artifacts_json: BTreeMap::new(),
        git_head_sha: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_storage::LocalFsBlobStore;

    #[tokio::test]
    async fn snapshot_guard_offloads_large_payload_to_blob_store() {
        let dir = std::env::temp_dir().join(format!("zf-snap-guard-{}", Uuid::new_v4()));
        let store = LocalFsBlobStore::new(&dir);
        let run_id = Uuid::new_v4();

        let small = json!({ "ok": true });
        let res_small = guard_snapshot_size(&store, run_id, "s", &small)
            .await
            .unwrap();
        assert_eq!(res_small, small);

        let large = json!({ "data": "x".repeat(MAX_INLINE_SNAPSHOT_BYTES + 128) });
        let res_large = guard_snapshot_size(&store, run_id, "big", &large)
            .await
            .unwrap();
        assert_eq!(res_large.get("__blob_ref__"), Some(&json!(true)));
        let uri = res_large["storage_uri"].as_str().unwrap();
        let bytes = store.read_uri(uri).await.unwrap();
        assert!(bytes.len() > MAX_INLINE_SNAPSHOT_BYTES);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
