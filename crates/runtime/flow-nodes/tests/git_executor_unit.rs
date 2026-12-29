#![deny(warnings)]
//! `GitExecutor` 离线端到端单元测试（裸仓库 clone / commit / push / log）。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use flow_harness::HarnessRegistry;
use flow_nodes::git::GitExecutor;
use flow_nodes::sandbox::ActiveSandbox;
use flow_nodes::{NodeExecutor, NodeRunContext};
use flow_protocol::{
    NodeExecutionPolicy, NodeKind, NodeSpec, SandboxSpec, WorkflowIr, WorkflowSnapshot,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn git_ctx(work: &Path, scratch: &Path, cfg: serde_json::Value) -> NodeRunContext {
    let (tx, _rx) = mpsc::channel(32);
    std::fs::create_dir_all(scratch).unwrap();
    let workflow = WorkflowIr {
        schema_version: "v1".into(),
        key: "git-test".into(),
        name: "git-test".into(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    NodeRunContext {
        run_id: uuid::Uuid::new_v4(),
        attempt: 1,
        rendered_config: cfg,
        workflow_vars: BTreeMap::new(),
        env: BTreeMap::new(),
        snapshot: WorkflowSnapshot {
            workflow,
            roles: BTreeMap::new(),
            skills: BTreeMap::new(),
            mcp_servers: BTreeMap::new(),
            rules: BTreeMap::new(),
            toolhub_tools: BTreeMap::new(),
            runtime_profiles: Default::default(),
            sandbox_profiles: Default::default(),
            frozen_at: Utc::now(),
        },
        workspace_dir: work.to_path_buf(),
        scratch_dir: scratch.to_path_buf(),
        artifact_root_dir: None,
        sandbox: ActiveSandbox::from_spec(&SandboxSpec::default(), work),
        harnesses: Arc::new(HarnessRegistry::with_defaults()),
        event_tx: tx,
        cancel: CancellationToken::new(),
    }
}

#[tokio::test]
async fn git_executor_handles_clone_commit_push_and_log_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let (bare, work, scratch) = (
        tmp.path().join("remote.git"),
        tmp.path().join("work"),
        tmp.path().join("scratch"),
    );
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--bare"])
            .arg(&bare)
            .status()
            .unwrap()
            .success()
    );

    let node = NodeSpec {
        id: "g".into(),
        title: "Git".into(),
        kind: NodeKind::Task {
            executor: "git".into(),
        },
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: Default::default(),
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };
    let bare_url = format!("file://{}", bare.display());
    let blocked_clone = GitExecutor
        .execute(
            &node,
            git_ctx(
                &work,
                &scratch,
                serde_json::json!({ "action": "clone", "url": bare_url, "dir": "." }),
            ),
        )
        .await;
    assert!(
        matches!(blocked_clone, Err(flow_nodes::NodeError::InvalidConfig(_))),
        "默认应拒绝 file:// 本地仓库 clone: {blocked_clone:?}"
    );

    assert!(
        std::process::Command::new("git")
            .args(["clone", "--", &bare_url, "."])
            .current_dir(&work)
            .status()
            .unwrap()
            .success()
    );

    std::fs::write(work.join("README.md"), "hello zhuye-flow\n").unwrap();
    for args in [
        ["config", "user.name", "Test"],
        ["config", "user.email", "test@zhuye.dev"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&work)
                .status()
                .unwrap()
                .success()
        );
    }

    let commit_out = GitExecutor
        .execute(
            &node,
            git_ctx(
                &work,
                &scratch,
                serde_json::json!({ "action": "commit", "message": "init commit" }),
            ),
        )
        .await
        .unwrap();
    assert_eq!(commit_out.outputs["action"], serde_json::json!("commit"));

    let branch_out = GitExecutor
        .execute(
            &node,
            git_ctx(
                &work,
                &scratch,
                serde_json::json!({ "action": "checkout", "branch": "feat/offline", "create": true }),
            ),
        )
        .await
        .unwrap();
    assert_eq!(branch_out.outputs["action"], serde_json::json!("checkout"));

    let push_blocked = GitExecutor
        .execute(
            &node,
            git_ctx(
                &work,
                &scratch,
                serde_json::json!({ "action": "push", "branch": "HEAD" }),
            ),
        )
        .await;
    assert!(
        push_blocked.is_err(),
        "protocol.file.allow=never 应拒绝向 file:// 远端 push"
    );

    let log_out = GitExecutor
        .execute(
            &node,
            git_ctx(
                &work,
                &scratch,
                serde_json::json!({ "action": "log", "limit": 5 }),
            ),
        )
        .await
        .unwrap();
    assert!(
        log_out.outputs["stdout"]
            .as_str()
            .unwrap()
            .contains("init commit")
    );
}
