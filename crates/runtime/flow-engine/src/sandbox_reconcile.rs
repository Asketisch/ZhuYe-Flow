#![deny(warnings)]
//! 沙盒生命周期收尾与 Worker 后台运维巡检（常驻沙盒启停/重置/销毁 + 孤儿即用沙盒自动回收）。

use std::collections::BTreeMap;
use std::path::PathBuf;

use flow_protocol::{FlowEventCategory, RunStatus, SandboxMode, SandboxSpec, SandboxStatus};
use flow_storage::RunRow;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::sandbox::{PreparedRunSandbox, persistent_workspace_path, setup_physical_sandbox};
use crate::sandbox_driver::{remove_docker_container, remove_workspace_dir, stop_docker_container};
use crate::state::emit_flow_event;
use crate::{EngineError, WorkflowEngine};

/// 在 Run 挂起、让出租约或终态结束时收尾沙盒：常驻保留释放，即用即销毁终态自动摧毁。
pub async fn finalize_run_sandbox(
    engine: &WorkflowEngine,
    run: &RunRow,
    prepared: &PreparedRunSandbox,
    outcome_status: RunStatus,
) {
    let Some(sandbox_id) = prepared.active.sandbox_id else {
        return;
    };
    match prepared.mode {
        SandboxMode::Persistent => {
            if prepared.owns_lock {
                let _ = engine
                    .storage()
                    .sandboxes()
                    .release_persistent(sandbox_id, run.id)
                    .await;
                emit_flow_event(
                    engine.storage(),
                    run.id,
                    None,
                    FlowEventCategory::Control,
                    "sandbox.released",
                    json!({
                        "sandbox_id": sandbox_id,
                        "mode": "persistent",
                        "kept": true,
                    }),
                )
                .await;
            }
        }
        SandboxMode::Ephemeral => {
            // 仅当 Run 成功、被取消或外部请求销毁时立即摧毁即用沙盒；
            // Run 失败时暂保留工作区以支持人工排障、查看 Diff 及原地放行/重试，待 Run 删除或显式销毁时回收。
            if matches!(outcome_status, RunStatus::Succeeded | RunStatus::Cancelled) {
                if let Some(cname) = prepared.active.container_name.as_deref() {
                    remove_docker_container(cname).await;
                }
                remove_workspace_dir(&prepared.active.workspace_dir).await;
                let _ = engine
                    .storage()
                    .sandboxes()
                    .mark_destroyed(sandbox_id)
                    .await;
                emit_flow_event(
                    engine.storage(),
                    run.id,
                    None,
                    FlowEventCategory::Control,
                    "sandbox.destroyed",
                    json!({
                        "sandbox_id": sandbox_id,
                        "mode": "ephemeral",
                        "final_status": outcome_status.as_str(),
                    }),
                )
                .await;
            } else {
                if let Some(cname) = prepared.active.container_name.as_deref() {
                    stop_docker_container(cname).await;
                }
                let _ = engine
                    .storage()
                    .sandboxes()
                    .update_runtime_state(
                        sandbox_id,
                        SandboxStatus::Ready,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                    )
                    .await;
                emit_flow_event(
                    engine.storage(),
                    run.id,
                    None,
                    FlowEventCategory::Control,
                    "sandbox.suspended",
                    json!({
                        "sandbox_id": sandbox_id,
                        "mode": "ephemeral",
                        "status": outcome_status.as_str(),
                    }),
                )
                .await;
            }
        }
    }
}

/// 由 Worker 后台调度的沙盒运维与孤儿清理循环（建置/启停/重置/销毁常驻沙盒 + 回收终态遗留即用沙盒）。
pub async fn reconcile_pending_sandboxes(engine: &WorkflowEngine) -> Result<(), EngineError> {
    let mut tasks = engine
        .storage()
        .sandboxes()
        .list_pending_worker_tasks()
        .await?;
    let ext_tasks = engine
        .storage()
        .sandboxes()
        .list_pending_extended_tasks()
        .await?;
    for row in ext_tasks {
        if !tasks.iter().any(|t| t.id == row.id) {
            tasks.push(row);
        }
    }
    let cancel = CancellationToken::new();

    for row in tasks {
        if row.mode == "ephemeral" || row.status == "destroy_requested" {
            if let Some(cname) = row.container_name.as_deref() {
                remove_docker_container(cname).await;
            }
            if let Some(ws) = row.workspace_path.as_deref() {
                remove_workspace_dir(PathBuf::from(ws).as_path()).await;
            }
            engine.storage().sandboxes().mark_destroyed(row.id).await?;
            let _ = engine
                .storage()
                .sandbox_events()
                .append(
                    row.id,
                    row.bound_run_id,
                    "sandbox.destroyed",
                    "info",
                    "沙箱已销毁",
                    json!({}),
                )
                .await;
            continue;
        }

        let prev_status = row.status.clone();
        let Some(claimed) = engine
            .storage()
            .sandboxes()
            .claim_maintenance(row.id, &prev_status, &engine.config().worker_id)
            .await?
        else {
            continue;
        };

        let ws = persistent_workspace_path(engine, &claimed);
        let spec: SandboxSpec =
            serde_json::from_value(claimed.spec_json.clone()).unwrap_or_default();
        let init_env: BTreeMap<String, String> = spec.env.plain.clone();
        let wid = engine.config().worker_id.clone();

        match prev_status.as_str() {
            "stop_requested" => {
                if let Some(cname) = claimed.container_name.as_deref() {
                    stop_docker_container(cname).await;
                }
                engine
                    .storage()
                    .sandboxes()
                    .update_runtime_state(
                        claimed.id,
                        SandboxStatus::Stopped,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(&wid),
                        None,
                    )
                    .await?;
                let _ = engine
                    .storage()
                    .sandbox_events()
                    .append(
                        claimed.id,
                        None,
                        "sandbox.stopped",
                        "info",
                        "容器已停止",
                        json!({}),
                    )
                    .await;
            }
            "pause_requested" | "unpause_requested" | "restart_requested" => {
                let (op, target_status) = match prev_status.as_str() {
                    "pause_requested" => ("pause", SandboxStatus::Paused),
                    "unpause_requested" => ("unpause", SandboxStatus::Ready),
                    _ => ("restart", SandboxStatus::Ready),
                };
                let cname = claimed.container_name.as_deref().unwrap_or_default();
                match crate::sandbox_docker_spec::docker_lifecycle_op(cname, op).await {
                    Ok(()) => {
                        engine
                            .storage()
                            .sandboxes()
                            .update_runtime_state(
                                claimed.id,
                                target_status,
                                None,
                                None,
                                None,
                                None,
                                None,
                                Some(&wid),
                                None,
                            )
                            .await?;
                        let _ = engine
                            .storage()
                            .sandbox_events()
                            .append(
                                claimed.id,
                                None,
                                &format!("sandbox.{op}"),
                                "info",
                                &format!("容器执行 {op} 成功"),
                                json!({}),
                            )
                            .await;
                    }
                    Err(err) => {
                        engine
                            .storage()
                            .sandboxes()
                            .update_runtime_state(
                                claimed.id,
                                SandboxStatus::Error,
                                None,
                                None,
                                None,
                                None,
                                None,
                                Some(&wid),
                                Some(&err.to_string()),
                            )
                            .await?;
                        let _ = engine
                            .storage()
                            .sandbox_events()
                            .append(
                                claimed.id,
                                None,
                                &format!("sandbox.{op}_failed"),
                                "error",
                                &err.to_string(),
                                json!({}),
                            )
                            .await;
                    }
                }
            }
            "provisioning" | "reset_requested" | "recreate_requested" => {
                if prev_status == "reset_requested" || prev_status == "recreate_requested" {
                    if let Some(cname) = claimed.container_name.as_deref() {
                        remove_docker_container(cname).await;
                    }
                    if prev_status == "reset_requested" {
                        remove_workspace_dir(&ws).await;
                    }
                }
                match setup_physical_sandbox(
                    engine,
                    &claimed,
                    &spec,
                    ws.clone(),
                    prev_status != "recreate_requested",
                    &init_env,
                    &cancel,
                )
                .await
                {
                    Ok((active, cid)) => {
                        let ws_str = active.workspace_dir.to_string_lossy().into_owned();
                        engine
                            .storage()
                            .sandboxes()
                            .update_runtime_state(
                                claimed.id,
                                SandboxStatus::Ready,
                                Some(active.driver.as_str()),
                                Some(&ws_str),
                                active.container_name.as_deref(),
                                cid.as_deref(),
                                None,
                                Some(&wid),
                                None,
                            )
                            .await?;
                        if let Some(cname) = active.container_name.as_deref() {
                            let hash = flow_domain::compute_sandbox_spec_hash(&spec);
                            if let Ok(snap) =
                                crate::sandbox_console::fetch_docker_inspect(cname, Some(&hash))
                                    .await
                            {
                                let _ = engine
                                    .storage()
                                    .sandboxes()
                                    .update_runtime_snapshot(claimed.id, &snap, Some(&hash))
                                    .await;
                            }
                        }
                        let _ = engine
                            .storage()
                            .sandbox_events()
                            .append(
                                claimed.id,
                                None,
                                "sandbox.ready",
                                "info",
                                &format!("沙箱就绪（触发动作: {prev_status}）"),
                                json!({ "driver": active.driver.as_str(), "image": active.image }),
                            )
                            .await;
                    }
                    Err(err) => {
                        engine
                            .storage()
                            .sandboxes()
                            .update_runtime_state(
                                claimed.id,
                                SandboxStatus::Error,
                                None,
                                Some(&ws.to_string_lossy()),
                                None,
                                None,
                                None,
                                Some(&wid),
                                Some(&err.to_string()),
                            )
                            .await?;
                        let _ = engine
                            .storage()
                            .sandbox_events()
                            .append(
                                claimed.id,
                                None,
                                "sandbox.error",
                                "error",
                                &err.to_string(),
                                json!({ "action": prev_status }),
                            )
                            .await;
                    }
                }
            }
            _ => {}
        }
    }
    let _ = crate::sandbox_tiered::reconcile_tier_transitions(
        engine,
        crate::sandbox_tiered::shared_admission(),
    )
    .await;
    Ok(())
}
