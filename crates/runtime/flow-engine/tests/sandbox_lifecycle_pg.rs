#![deny(warnings)]
//! 常驻沙盒与即用即销毁沙盒全生命周期 PostgreSQL 集成测试。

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
async fn persistent_and_ephemeral_sandboxes_full_lifecycle() {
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
            &format!("sbx_{suffix}@zhuye.dev"),
            "SandboxTester",
            "dummy_hash",
            "platform_admin",
        )
        .await
        .unwrap();
    let proj = storage
        .projects()
        .create_project(&format!("sbx_proj_{suffix}"), "Sandbox Test", "", owner.id)
        .await
        .unwrap();

    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: format!("sbx-worker-{suffix}"),
            workspace_base: ws.path().to_path_buf(),
            vault: None,
            max_parallel_nodes: 2,
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );

    // 1. 常驻沙盒：Run 1 写入状态文件，Run 2 继承并追加同一常驻目录
    let sbx_key = format!("dev-box-{suffix}");
    let persistent_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_persist_{suffix}"),
        name: "Persistent Sandbox Flow".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            mode: SandboxMode::Persistent,
            driver: "passthrough".to_string(),
            sandbox_ref: Some(sbx_key.clone()),
            init_commands: vec!["echo init-ok > .seed_ready".to_string()],
            ..Default::default()
        },
        nodes: vec![shell_node(
            "step_write",
            "echo step >> state.log",
            vec![ArtifactContract {
                name: "state_log".to_string(),
                path: "state.log".to_string(),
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
            &persistent_ir,
            Some(owner.id),
            true,
        )
        .await
        .unwrap();
    let snap_p = WorkflowSnapshot {
        workflow: persistent_ir,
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
        .get_persistent_by_key(Some(proj.id), &sbx_key)
        .await
        .unwrap()
        .expect("常驻沙盒应存在");
    assert_eq!(p_row.status, "ready");
    let p_dir = std::path::PathBuf::from(p_row.workspace_path.as_deref().unwrap());
    assert!(p_dir.join(".seed_ready").exists());
    assert_eq!(
        std::fs::read_to_string(p_dir.join("state.log"))
            .unwrap()
            .lines()
            .count(),
        1
    );

    // Run 2 复用同一个常驻沙盒，state.log 应累积到 2 行
    let r2 = storage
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
    assert_eq!(
        std::fs::read_to_string(p_dir.join("state.log"))
            .unwrap()
            .lines()
            .count(),
        2
    );

    // 2. 即用即销毁沙盒：从常驻沙盒 CoW 派生，修改文件但不污染母版，Run 结束自动销毁
    let eph_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_eph_{suffix}"),
        name: "Ephemeral CoW Flow".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            mode: SandboxMode::Ephemeral,
            driver: "passthrough".to_string(),
            sandbox_ref: Some(sbx_key.clone()),
            ..Default::default()
        },
        nodes: vec![shell_node(
            "step_mutate",
            "echo ephemeral >> state.log && cp state.log out.log",
            vec![ArtifactContract {
                name: "out_log".to_string(),
                path: "out.log".to_string(),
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
    let r3 = storage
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
    let c3 = storage
        .runs()
        .claim_specific_run(r3.id, &engine.config().worker_id, 60)
        .await
        .unwrap()
        .unwrap();
    let o3 = engine
        .execute_run(&c3, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(o3.status, RunStatus::Succeeded);

    // 验证即用沙盒看到了母版的 2 行 + 自身追加的第 3 行
    let arts = storage
        .artifacts()
        .list_for_run(r3.id, false)
        .await
        .unwrap();
    let out_bytes = storage
        .blob_store()
        .read_uri(&arts[0].storage_uri)
        .await
        .unwrap();
    let out_txt = String::from_utf8(out_bytes).unwrap();
    assert_eq!(out_txt.lines().count(), 3);

    // 母版常驻沙盒仍只有 2 行，且即用沙盒目录已被自动销毁
    assert_eq!(
        std::fs::read_to_string(p_dir.join("state.log"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    let eph_row = storage
        .sandboxes()
        .get_for_run(r3.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(eph_row.mode, "ephemeral");
    assert_eq!(eph_row.status, "destroyed");
    assert!(!std::path::Path::new(eph_row.workspace_path.as_deref().unwrap()).exists());
}
