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
    let cp = storage
        .debug_pins()
        .append_checkpoint(
            run_id,
            parent_checkpoint_id,
            step,
            source,
            node_id,
            &vars_hash,
            completed_node_hashes,
            &json!({ "blob_uri": uri, "size_bytes": encoded.len() }),
        )
        .await?;
    Ok(cp.id)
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
