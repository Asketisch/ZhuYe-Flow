#![deny(warnings)]
//! 双模式沙盒运行前建置与绑定调度（常驻沙盒 `persistent` 与即用即销毁沙盒 `ephemeral`）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use flow_nodes::ActiveSandbox;
use flow_protocol::{
    FlowEventCategory, SandboxDriver, SandboxMode, SandboxSpec, SandboxStatus, WorkflowSnapshot,
};
use flow_storage::{NewSandboxParams, RunRow, SandboxRow};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::sandbox_driver::{
    clone_workspace_cow, ensure_docker_container, execute_init_commands, remove_docker_container,
    remove_workspace_dir, resolve_docker_image, resolve_effective_driver,
};
use crate::state::emit_flow_event;
use crate::{EngineError, WorkflowEngine};

/// 单次 Run 绑定完成的沙盒句柄。
#[derive(Debug, Clone)]
pub struct PreparedRunSandbox {
    pub active: ActiveSandbox,
    pub mode: SandboxMode,
    pub owns_lock: bool,
}

fn short_id(id: uuid::Uuid) -> String {
    id.simple().to_string()[..12].to_string()
}

pub(crate) fn persistent_workspace_path(engine: &WorkflowEngine, sandbox: &SandboxRow) -> PathBuf {
    sandbox
        .workspace_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || {
                engine
                    .config()
                    .workspace_base
                    .join("sandboxes")
                    .join("persistent")
                    .join(sandbox.id.to_string())
            },
            PathBuf::from,
        )
}

fn ephemeral_workspace_path(engine: &WorkflowEngine, run_id: uuid::Uuid) -> PathBuf {
    engine
        .config()
        .workspace_base
        .join("sandboxes")
        .join("ephemeral")
        .join(format!("run_{run_id}"))
}

pub(crate) async fn setup_physical_sandbox(
    engine: &WorkflowEngine,
    row: &SandboxRow,
    spec: &SandboxSpec,
    workspace_dir: PathBuf,
    run_init: bool,
    env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<(ActiveSandbox, Option<String>), EngineError> {
    tokio::fs::create_dir_all(&workspace_dir).await?;
    let requested = spec
        .resolved_driver()
        .ok_or_else(|| EngineError::Domain(format!("工作流声明了未知沙箱驱动: {}", spec.driver)))?;
    let explicit_image = spec
        .image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let driver = resolve_effective_driver(
        requested,
        explicit_image.is_some(),
        spec.isolated_workspace,
        &workspace_dir,
    )
    .await?;

    let (container_name, container_id, resolved_image) = if driver == SandboxDriver::Docker {
        let prefix = if row.mode == "persistent" {
            "zf-sbx-p"
        } else {
            "zf-sbx-e"
        };
        let cname = row
            .container_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{prefix}-{}", short_id(row.id)));
        let img = resolve_docker_image(explicit_image.or(row.image.as_deref())).await;
        let cid = ensure_docker_container(
            &cname,
            &img,
            &engine.config().workspace_base,
            &workspace_dir,
            spec,
        )
        .await?;
        (Some(cname), Some(cid), Some(img))
    } else {
        (None, None, explicit_image.map(ToString::to_string))
    };

    let active = ActiveSandbox {
        sandbox_id: Some(row.id),
        key: row.key.clone(),
        mode: SandboxMode::parse(&row.mode).unwrap_or(SandboxMode::Ephemeral),
        driver,
        workspace_dir,
        container_name,
        image: resolved_image,
        allowed_domains: spec.allowed_domains.clone(),
    };

    if run_init {
        execute_init_commands(&active, &spec.init_commands, env, cancel).await?;
    }

    Ok((active, container_id))
}

/// 为当前 Run 准备常驻沙盒或即用即销毁沙盒环境。
pub async fn prepare_run_sandbox(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &WorkflowSnapshot,
    decrypted_env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<PreparedRunSandbox, EngineError> {
    let spec = &snapshot.workflow.sandbox;
    match spec.mode {
        SandboxMode::Persistent => {
            prepare_persistent_sandbox(engine, run, spec, decrypted_env, cancel).await
        }
        SandboxMode::Ephemeral => {
            prepare_ephemeral_sandbox(engine, run, spec, decrypted_env, cancel).await
        }
    }
}

async fn prepare_persistent_sandbox(
    engine: &WorkflowEngine,
    run: &RunRow,
    spec: &SandboxSpec,
    decrypted_env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<PreparedRunSandbox, EngineError> {
    let target_key = spec
        .sandbox_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");

    let row = engine
        .storage()
        .sandboxes()
        .ensure_persistent(NewSandboxParams {
            project_id: run.project_id,
            key: target_key.to_string(),
            name: format!("常驻沙盒 ({target_key})"),
            mode: SandboxMode::Persistent,
            driver: spec.driver.clone(),
            image: spec.image.clone(),
            workspace_path: None,
            container_name: None,
            source_sandbox_id: None,
            bound_run_id: None,
            spec: spec.clone(),
            created_by: run.triggered_by,
        })
        .await?;

    if let Some(parent_id) = run.parent_run_id
        && row.active_run_id == Some(parent_id)
    {
        let ws = persistent_workspace_path(engine, &row);
        let row_spec: SandboxSpec =
            serde_json::from_value(row.spec_json.clone()).unwrap_or_else(|_| spec.clone());
        let (active, _) =
            setup_physical_sandbox(engine, &row, &row_spec, ws, false, decrypted_env, cancel)
                .await?;
        let _ = engine.storage().runs().set_sandbox_id(run.id, row.id).await;
        return Ok(PreparedRunSandbox {
            active,
            mode: SandboxMode::Persistent,
            owns_lock: false,
        });
    }

    let mut acquired = None;
    for _ in 0..30 {
        if cancel.is_cancelled() {
            return Err(EngineError::Execution("运行已被取消".to_string()));
        }
        if let Some(claimed) = engine
            .storage()
            .sandboxes()
            .acquire_persistent(row.id, run.id, &engine.config().worker_id)
            .await?
        {
            acquired = Some(claimed);
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let locked = acquired.ok_or_else(|| {
        EngineError::Execution(format!(
            "常驻沙盒 `{target_key}` 正在被其他运行占用，请稍后重试或改用即用即销毁沙盒"
        ))
    })?;

    let ws = persistent_workspace_path(engine, &locked);
    if row.status == "reset_requested" {
        if let Some(cname) = locked.container_name.as_deref() {
            remove_docker_container(cname).await;
        }
        remove_workspace_dir(&ws).await;
    }
    let need_init = !ws.exists()
        || locked.workspace_path.is_none()
        || matches!(row.status.as_str(), "provisioning" | "reset_requested");
    let effective_spec: SandboxSpec =
        serde_json::from_value(locked.spec_json.clone()).unwrap_or_else(|_| spec.clone());

    let setup_res = setup_physical_sandbox(
        engine,
        &locked,
        &effective_spec,
        ws,
        need_init,
        decrypted_env,
        cancel,
    )
    .await;

    let (active, cid) = match setup_res {
        Ok(res) => res,
        Err(err) => {
            let _ = engine
                .storage()
                .sandboxes()
                .update_runtime_state(
                    locked.id,
                    SandboxStatus::Error,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(&engine.config().worker_id),
                    Some(&err.to_string()),
                )
                .await;
            return Err(err);
        }
    };

    let ws_str = active.workspace_dir.to_string_lossy().into_owned();
    engine
        .storage()
        .sandboxes()
        .update_runtime_state(
            locked.id,
            SandboxStatus::Busy,
            Some(active.driver.as_str()),
            Some(&ws_str),
            active.container_name.as_deref(),
            cid.as_deref(),
            Some(run.id),
            Some(&engine.config().worker_id),
            None,
        )
        .await?;
    engine
        .storage()
        .runs()
        .set_sandbox_id(run.id, locked.id)
        .await?;

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Control,
        "sandbox.attached",
        json!({
            "sandbox_id": locked.id,
            "key": locked.key,
            "mode": "persistent",
            "driver": active.driver.as_str(),
            "workspace_path": ws_str,
            "container_name": active.container_name,
        }),
    )
    .await;

    Ok(PreparedRunSandbox {
        active,
        mode: SandboxMode::Persistent,
        owns_lock: true,
    })
}

async fn prepare_ephemeral_sandbox(
    engine: &WorkflowEngine,
    run: &RunRow,
    spec: &SandboxSpec,
    decrypted_env: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<PreparedRunSandbox, EngineError> {
    if let Some(existing) = engine
        .storage()
        .sandboxes()
        .get_ephemeral_for_run(run.id)
        .await?
    {
        let ws = existing
            .workspace_path
            .as_deref()
            .map_or_else(|| ephemeral_workspace_path(engine, run.id), PathBuf::from);
        let (active, cid) =
            setup_physical_sandbox(engine, &existing, spec, ws, false, decrypted_env, cancel)
                .await?;
        let ws_str = active.workspace_dir.to_string_lossy().into_owned();
        engine
            .storage()
            .sandboxes()
            .update_runtime_state(
                existing.id,
                SandboxStatus::Busy,
                Some(active.driver.as_str()),
                Some(&ws_str),
                active.container_name.as_deref(),
                cid.as_deref(),
                Some(run.id),
                Some(&engine.config().worker_id),
                None,
            )
            .await?;
        let _ = engine
            .storage()
            .runs()
            .set_sandbox_id(run.id, existing.id)
            .await;

        emit_flow_event(
            engine.storage(),
            run.id,
            None,
            FlowEventCategory::Control,
            "sandbox.resumed",
            json!({
                "sandbox_id": existing.id,
                "mode": "ephemeral",
                "driver": active.driver.as_str(),
                "workspace_path": ws_str,
                "container_name": active.container_name,
            }),
        )
        .await;

        return Ok(PreparedRunSandbox {
            active,
            mode: SandboxMode::Ephemeral,
            owns_lock: true,
        });
    }

    let ws = ephemeral_workspace_path(engine, run.id);
    let mut source_sandbox_id = None;
    if let Some(seed_key) = spec
        .sandbox_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let seed_row = engine
            .storage()
            .sandboxes()
            .get_persistent_by_key(run.project_id, seed_key)
            .await?
            .ok_or_else(|| {
                EngineError::Domain(format!(
                    "即用即销毁沙盒引用的种子常驻沙盒 `{seed_key}` 不存在"
                ))
            })?;
        let seed_ws = persistent_workspace_path(engine, &seed_row);
        clone_workspace_cow(&seed_ws, &ws).await?;
        source_sandbox_id = Some(seed_row.id);
    }

    let created = engine
        .storage()
        .sandboxes()
        .create_sandbox(NewSandboxParams {
            project_id: run.project_id,
            key: format!("run-{}", short_id(run.id)),
            name: format!("即用即销毁沙盒 #{}", short_id(run.id)),
            mode: SandboxMode::Ephemeral,
            driver: spec.driver.clone(),
            image: spec.image.clone(),
            workspace_path: Some(ws.to_string_lossy().into_owned()),
            container_name: None,
            source_sandbox_id,
            bound_run_id: Some(run.id),
            spec: spec.clone(),
            created_by: run.triggered_by,
        })
        .await?;

    let setup_res = setup_physical_sandbox(
        engine,
        &created,
        spec,
        ws.clone(),
        true,
        decrypted_env,
        cancel,
    )
    .await;

    let (active, cid) = match setup_res {
        Ok(res) => res,
        Err(err) => {
            if let Some(cname) = created.container_name.as_deref() {
                remove_docker_container(cname).await;
            }
            remove_docker_container(&format!("zf-sbx-e-{}", short_id(created.id))).await;
            remove_workspace_dir(&ws).await;
            let _ = engine
                .storage()
                .sandboxes()
                .mark_destroyed(created.id)
                .await;
            return Err(err);
        }
    };

    let ws_str = active.workspace_dir.to_string_lossy().into_owned();
    engine
        .storage()
        .sandboxes()
        .update_runtime_state(
            created.id,
            SandboxStatus::Busy,
            Some(active.driver.as_str()),
            Some(&ws_str),
            active.container_name.as_deref(),
            cid.as_deref(),
            Some(run.id),
            Some(&engine.config().worker_id),
            None,
        )
        .await?;
    engine
        .storage()
        .runs()
        .set_sandbox_id(run.id, created.id)
        .await?;

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Control,
        "sandbox.provisioned",
        json!({
            "sandbox_id": created.id,
            "key": created.key,
            "mode": "ephemeral",
            "driver": active.driver.as_str(),
            "workspace_path": ws_str,
            "container_name": active.container_name,
            "source_sandbox_id": source_sandbox_id,
        }),
    )
    .await;

    Ok(PreparedRunSandbox {
        active,
        mode: SandboxMode::Ephemeral,
        owns_lock: true,
    })
}
