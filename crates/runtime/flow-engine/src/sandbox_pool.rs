#![deny(warnings)]
//! Run 级按需多容器沙箱槽位池（`RunSandboxPool`）。
//!
//! 隔离策略（需求 3 / A3）：
//! - 若节点有效 `SandboxSpec` 哈希与工作流基础容器完全一致，直接复用基础容器（零额外开销）；
//! - 若节点通过 `AgentRuntimeProfile.sandbox` 或 `node.sandbox` 改变了镜像/驱动/网络/配额，
//!   则按 `effective_spec_hash` 懒创建并缓存独立槽位容器 `zf-sbx-n-<run8>-<hash8>`，
//!   与基础容器共享同一个 `/workspace` 卷以便制品无缝流转；
//! - Run 挂起或结束时统一清理所有派生辅助容器及其出口代理。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use flow_domain::{apply_sandbox_patch, compute_sandbox_spec_hash};
use flow_nodes::ActiveSandbox;
use flow_protocol::{
    FlowEventCategory, NodeKind, NodeSpec, SandboxDriver, SandboxMode, SandboxSpec,
    WorkflowSnapshot,
};
use flow_storage::PgStorage;
use serde_json::json;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::EngineError;
use crate::sandbox_driver::{
    ensure_docker_container, remove_docker_container, resolve_docker_image,
    resolve_effective_driver,
};
use crate::state::emit_flow_event;

/// Run 内共享的按需沙箱槽位池。
#[derive(Clone)]
pub struct RunSandboxPool {
    run_id: Uuid,
    workspace_base: PathBuf,
    workspace_dir: PathBuf,
    base_sandbox: ActiveSandbox,
    base_spec: SandboxSpec,
    base_spec_hash: String,
    storage: PgStorage,
    slots: Arc<Mutex<BTreeMap<String, ActiveSandbox>>>,
    aux_containers: Arc<Mutex<Vec<String>>>,
}

impl RunSandboxPool {
    /// 初始化绑定当前 Run 基础容器的槽位池。
    pub fn new(
        run_id: Uuid,
        workspace_base: PathBuf,
        workspace_dir: PathBuf,
        base_sandbox: ActiveSandbox,
        base_spec: SandboxSpec,
        storage: PgStorage,
    ) -> Self {
        let base_spec_hash = compute_sandbox_spec_hash(&base_spec);
        Self {
            run_id,
            workspace_base,
            workspace_dir,
            base_sandbox,
            base_spec,
            base_spec_hash,
            storage,
            slots: Arc::new(Mutex::new(BTreeMap::new())),
            aux_containers: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// 计算节点生效的沙箱规格（依次叠加 `RuntimeProfile.sandbox` 与 `node.sandbox`）。
    pub fn resolve_node_sandbox_spec(
        &self,
        node: &NodeSpec,
        snapshot: &WorkflowSnapshot,
    ) -> SandboxSpec {
        let mut eff = self.base_spec.clone();
        if let NodeKind::Agent {
            runtime_override, ..
        } = &node.kind
            && let Some(ref prof_key) = runtime_override.runtime_profile_ref
            && let Some(prof) = snapshot.runtime_profiles.get(prof_key)
            && let Some(ref patch) = prof.sandbox
        {
            eff = apply_sandbox_patch(&eff, patch);
        }
        if let Some(ref patch) = node.sandbox {
            eff = apply_sandbox_patch(&eff, patch);
        }
        eff
    }

    /// 为指定节点获取或懒创建匹配的物理沙箱槽位（返回 `(ActiveSandbox, effective_spec_hash)`）。
    pub async fn acquire_for_node(
        &self,
        node: &NodeSpec,
        snapshot: &WorkflowSnapshot,
        _cancel: &CancellationToken,
    ) -> Result<(ActiveSandbox, String), EngineError> {
        let eff_spec = self.resolve_node_sandbox_spec(node, snapshot);
        let eff_hash = compute_sandbox_spec_hash(&eff_spec);
        if eff_hash == self.base_spec_hash {
            return Ok((self.base_sandbox.clone(), eff_hash));
        }
        if let Some(cached) = self.slots.lock().await.get(&eff_hash).cloned() {
            return Ok((cached, eff_hash));
        }

        let requested = eff_spec.resolved_driver().ok_or_else(|| {
            EngineError::Domain(format!(
                "节点 `{}` 声明了未知沙箱驱动: {}",
                node.id, eff_spec.driver
            ))
        })?;
        let explicit_image = eff_spec
            .image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let driver = resolve_effective_driver(
            requested,
            explicit_image.is_some(),
            eff_spec.isolated_workspace,
            &self.workspace_dir,
        )
        .await?;

        let (container_name, resolved_image) =
            if matches!(driver, SandboxDriver::Docker | SandboxDriver::Gvisor) {
                let run8 = &self.run_id.simple().to_string()[..8];
                let hash8 = &eff_hash[..eff_hash.len().min(8)];
                let cname = format!("zf-sbx-n-{run8}-{hash8}");
                let img = resolve_docker_image(explicit_image).await;
                ensure_docker_container(
                    &cname,
                    self.base_sandbox.sandbox_id,
                    &img,
                    &self.workspace_base,
                    &self.workspace_dir,
                    &eff_spec,
                )
                .await?;
                self.aux_containers.lock().await.push(cname.clone());
                emit_flow_event(
                    &self.storage,
                    self.run_id,
                    Some(&node.id),
                    FlowEventCategory::Control,
                    "sandbox.node_slot_provisioned",
                    json!({
                        "container_name": cname,
                        "image": img,
                        "spec_hash": eff_hash,
                        "driver": driver.as_str(),
                    }),
                )
                .await;
                (Some(cname), Some(img))
            } else {
                (None, explicit_image.map(ToString::to_string))
            };

        let slot = ActiveSandbox {
            sandbox_id: self.base_sandbox.sandbox_id,
            key: format!(
                "{}-{}",
                self.base_sandbox.key,
                &eff_hash[..eff_hash.len().min(6)]
            ),
            mode: SandboxMode::Ephemeral,
            driver,
            workspace_dir: self.workspace_dir.clone(),
            container_name,
            image: resolved_image,
            allowed_domains: eff_spec.allowed_domains.clone(),
        };
        self.slots
            .lock()
            .await
            .insert(eff_hash.clone(), slot.clone());
        Ok((slot, eff_hash))
    }

    /// 清理本 Run 派生的全部节点级辅助容器（保留基础容器由上层生命周期管理）。
    pub async fn cleanup_all(&self) {
        let names: Vec<String> = self.aux_containers.lock().await.drain(..).collect();
        for cname in names {
            remove_docker_container(&cname).await;
        }
        self.slots.lock().await.clear();
    }
}
