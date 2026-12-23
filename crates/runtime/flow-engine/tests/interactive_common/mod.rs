#![allow(dead_code)]
//! 交互式 DAG 集成测试公共构造器（仅用于 `interactive_*` 测试套件）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flow_engine::{EngineConfig, EngineOutcome, WorkflowEngine};
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{
    EdgeSpec, JoinRule, NodeExecutionPolicy, NodeInteractionSpec, NodeKind, NodeSpec,
};
use flow_storage::{PgStorage, StorageConfig};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub fn pg_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".to_string()
    })
}

pub async fn setup_pg_and_engine(
    ws: &Path,
    blob_dir: &Path,
    worker_id: &str,
    prefix: &str,
) -> (PgStorage, WorkflowEngine, Uuid, Uuid) {
    let storage = PgStorage::connect(&StorageConfig {
        database_url: pg_url(),
        artifact_root_dir: blob_dir.to_path_buf(),
    })
    .await
    .expect("需先运行 `make dev-db` 启动 PG 17");
    storage.migrate().await.unwrap();

    let suffix = Uuid::new_v4().simple().to_string();
    let owner = storage
        .users()
        .create_user(
            &format!("{prefix}_{suffix}@zhuye.dev"),
            "InteractiveTester",
            "dummy_hash",
            "platform_admin",
        )
        .await
        .unwrap();
    let proj = storage
        .projects()
        .create_project(
            &format!("{prefix}_proj_{suffix}"),
            "Interactive DAG",
            "",
            owner.id,
        )
        .await
        .unwrap();
    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: worker_id.to_string(),
            workspace_base: ws.to_path_buf(),
            vault: None,
            max_parallel_nodes: 3,
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );
    (storage, engine, owner.id, proj.id)
}

pub fn make_task(
    id: &str,
    executor: &str,
    config: BTreeMap<String, serde_json::Value>,
) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        title: id.to_string(),
        kind: NodeKind::Task {
            executor: executor.to_string(),
        },
        enabled: true,
        config,
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: NodeInteractionSpec::default(),
        sandbox: None,
    }
}

pub fn shell_task(id: &str, cmd: &str) -> NodeSpec {
    make_task(
        id,
        "shell",
        BTreeMap::from([("command".to_string(), json!(cmd))]),
    )
}

pub fn edge(source: &str, target: &str) -> EdgeSpec {
    EdgeSpec {
        id: None,
        source: source.to_string(),
        target: target.to_string(),
        condition: Default::default(),
    }
}

pub async fn claim_and_run(
    storage: &PgStorage,
    engine: &WorkflowEngine,
    run_id: Uuid,
    worker_id: &str,
) -> EngineOutcome {
    let claimed = storage
        .runs()
        .claim_specific_run(run_id, worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    engine
        .execute_run(&claimed, CancellationToken::new())
        .await
        .unwrap()
}

pub fn init_bare_repo(root: &Path) -> PathBuf {
    let bare = root.join("origin.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&seed).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--bare"])
            .arg(&bare)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["clone", bare.to_str().unwrap(), seed.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(seed.join("BASE.md"), "base\n").unwrap();
    for args in [
        vec!["config", "user.name", "Tester"],
        vec!["config", "user.email", "tester@zhuye.dev"],
        vec!["checkout", "-B", "main"],
        vec!["add", "."],
        vec!["commit", "-m", "init"],
        vec!["push", "-u", "origin", "main"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(&seed)
                .status()
                .unwrap()
                .success()
        );
    }
    bare
}
