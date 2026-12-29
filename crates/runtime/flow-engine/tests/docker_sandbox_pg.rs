#![deny(warnings)]
//! Docker 容器级常驻沙盒与即用即销毁沙盒生命周期集成测试。

use std::collections::BTreeMap;
use std::sync::Arc;

use flow_engine::{EngineConfig, WorkflowEngine};
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{
    ArtifactContract, JoinRule, NodeExecutionPolicy, NodeKind, NodeSpec, RunStatus, SandboxMode,
    SandboxSpec, WorkflowIr, WorkflowSnapshot,
};
use flow_storage::{PgStorage, StorageConfig};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn pg_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".to_string()
    })
}

fn shell_node(id: &str, command: &str, artifacts: Vec<ArtifactContract>) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        title: id.to_string(),
        kind: NodeKind::Task {
            executor: "shell".to_string(),
        },
        enabled: true,
        config: BTreeMap::from([("command".to_string(), json!(command))]),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: artifacts,
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    }
}

#[tokio::test]
async fn docker_container_persistent_and_ephemeral_lifecycle() {
    if !flow_engine::sandbox_driver::docker_available().await {
        eprintln!("跳过 Docker 容器沙盒集成测试：Docker 不可用");
        return;
    }

    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let storage = PgStorage::connect(&StorageConfig {
        database_url: pg_url(),
        artifact_root_dir: blob_dir.path().to_path_buf(),
    })
    .await
    .expect("需先运行 `make dev-db` 启动 PG 17");
    storage.migrate().await.unwrap();

    let suffix = Uuid::new_v4().simple().to_string();
    let owner = storage
        .users()
        .create_user(
            &format!("dsbx_{suffix}@zhuye.dev"),
            "DockerTester",
            "dummy_hash",
            "platform_admin",
        )
        .await
        .unwrap();
    let proj = storage
        .projects()
        .create_project(
            &format!("dsbx_proj_{suffix}"),
            "Docker Sandbox",
            "",
            owner.id,
        )
        .await
        .unwrap();

    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: format!("dsbx-worker-{suffix}"),
            workspace_base: ws.path().to_path_buf(),
            vault: None,
            max_parallel_nodes: 2,
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );

    let test_image = match std::env::var("ZHUYE_FLOW_SANDBOX_IMAGE") {
        Ok(img) if !img.trim().is_empty() => img,
        _ => flow_engine::sandbox_driver::resolve_docker_image(None).await,
    };

    // 1. Docker 常驻沙盒：容器与工作区文件跨 Run 保留
    let pkey = format!("dk-persist-{suffix}");
    let persist_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_dk_p_{suffix}"),
        name: "Docker Persistent".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            mode: SandboxMode::Persistent,
            driver: "docker".to_string(),
            sandbox_ref: Some(pkey.clone()),
            image: Some(test_image.clone()),
            ..Default::default()
        },
        nodes: vec![shell_node(
            "dk_step",
            "echo hit >> counter.txt && cat counter.txt > out.txt",
            vec![ArtifactContract {
                name: "out".to_string(),
                path: "out.txt".to_string(),
                media_type: Some("text/plain".to_string()),
                required: true,
            }],
        )],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf_p = storage
        .workflows()
        .upsert_workflow(
            Some(proj.id),
            false,
            None,
            "",
            &persist_ir,
            Some(owner.id),
            true,
        )
        .await
        .unwrap();
    let snap_p = WorkflowSnapshot {
        workflow: persist_ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let r1 = storage
        .runs()
        .create_run(
            Some(proj.id),
            wf_p.id,
            1,
            None,
            Some(owner.id),
            json!(snap_p),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    let c1 = storage
        .runs()
        .claim_specific_run(r1.id, &engine.config().worker_id, 60)
        .await
        .unwrap()
        .unwrap();
    let o1 = engine
        .execute_run(&c1, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(o1.status, RunStatus::Succeeded);

    let p_row = storage
        .sandboxes()
        .get_persistent_by_key(Some(proj.id), &pkey)
        .await
        .unwrap()
        .unwrap();
    let p_cname = p_row.container_name.clone().unwrap();
    let p_inspect = tokio::process::Command::new("docker")
        .args(["inspect", &p_cname])
        .status()
        .await
        .unwrap();
    assert!(p_inspect.success(), "Docker 常驻沙盒容器应继续保留");

    // 2. Docker 即用即销毁沙盒：执行完成后自动销毁容器与目录
    let eph_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_dk_e_{suffix}"),
        name: "Docker Ephemeral".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            mode: SandboxMode::Ephemeral,
            driver: "docker".to_string(),
            image: Some(test_image),
            ..Default::default()
        },
        nodes: vec![shell_node(
            "dk_eph",
            "echo disposable > result.txt",
            vec![ArtifactContract {
                name: "res".to_string(),
                path: "result.txt".to_string(),
                media_type: Some("text/plain".to_string()),
                required: true,
            }],
        )],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf_e = storage
        .workflows()
        .upsert_workflow(
            Some(proj.id),
            false,
            None,
            "",
            &eph_ir,
            Some(owner.id),
            true,
        )
        .await
        .unwrap();
    let snap_e = WorkflowSnapshot {
        workflow: eph_ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let r2 = storage
        .runs()
        .create_run(
            Some(proj.id),
            wf_e.id,
            1,
            None,
            Some(owner.id),
            json!(snap_e),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    let c2 = storage
        .runs()
        .claim_specific_run(r2.id, &engine.config().worker_id, 60)
        .await
        .unwrap()
        .unwrap();
    let o2 = engine
        .execute_run(&c2, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(o2.status, RunStatus::Succeeded);

    let e_row = storage
        .sandboxes()
        .get_for_run(r2.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(e_row.status, "destroyed");
    let e_cname = e_row.container_name.unwrap();
    let e_inspect = tokio::process::Command::new("docker")
        .args(["inspect", &e_cname])
        .status()
        .await
        .unwrap();
    assert!(
        !e_inspect.success(),
        "Docker 即用即销毁沙盒容器应已被自动清除"
    );

    // 清理常驻测试容器
    flow_engine::sandbox_driver::remove_docker_container(&p_cname).await;
}
