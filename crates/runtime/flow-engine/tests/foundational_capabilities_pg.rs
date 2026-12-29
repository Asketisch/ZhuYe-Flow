#![deny(warnings)]
//! 基础工程能力集成测试：Git 仓库自动检出与工作分支、Rules/Issues/Revisions 仓储、
//! 人工接管前产物提前归档、工作区协同 RPC 与节点手动放行/重试（全离线）。

use std::collections::BTreeMap;
use std::sync::Arc;

use flow_engine::{EngineConfig, WorkflowEngine, workspace_ops::process_pending_workspace_ops};
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{
    AgentRoleSpec, AgentSelfLoopPolicy, ArtifactContract, EdgeSpec, JoinRule, NodeExecutionPolicy,
    NodeKind, NodeSpec, RepositorySpec, RuleSpec, RunStatus, SandboxSpec, VerificationGate,
    WorkflowIr, WorkflowMetadata, WorkflowSnapshot,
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

fn init_local_bare_repo_with_main(root: &std::path::Path) -> std::path::PathBuf {
    let bare = root.join("origin.git");
    let seed = root.join("seed_work");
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
    std::fs::write(seed.join("README.md"), "# Seed Repo\n").unwrap();
    for args in [
        vec!["config", "user.name", "Seed"],
        vec!["config", "user.email", "seed@zhuye.dev"],
        vec!["checkout", "-B", "main"],
        vec!["add", "."],
        vec!["commit", "-m", "initial main commit"],
        vec!["push", "-u", "origin", "main"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(&seed)
                .status()
                .unwrap()
                .success(),
            "git {:?} failed",
            args
        );
    }
    bare
}

#[tokio::test]
async fn git_prep_rules_revisions_human_artifacts_workspace_rpc_and_pass_node_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let repo_tmp = tempfile::tempdir().unwrap();
    let bare_repo = init_local_bare_repo_with_main(repo_tmp.path());

    let storage = PgStorage::connect(&StorageConfig {
        database_url: pg_url(),
        artifact_root_dir: blob_dir.path().to_path_buf(),
    })
    .await
    .expect("需要可用的 PostgreSQL 17");
    storage.migrate().await.unwrap();

    let suffix = Uuid::new_v4().simple().to_string();
    let owner = storage
        .users()
        .create_user(
            &format!("fc_{suffix}@zhuye.dev"),
            "FoundationalTester",
            "dummy_hash",
            "platform_admin",
        )
        .await
        .unwrap();
    let proj = storage
        .projects()
        .create_project(&format!("fc_proj_{suffix}"), "Foundational", "", owner.id)
        .await
        .unwrap();

    // 1. Rules CRUD + 角色版本恢复 + 安全删除拦截
    let rule = RuleSpec {
        key: format!("strict_rule_{suffix}"),
        name: "严格工程规则".to_string(),
        description: "desc".to_string(),
        content: "MUST write tests".to_string(),
        priority: 200,
        shared: false,
    };
    let rule_row = storage
        .catalog()
        .upsert_rule(Some(proj.id), &rule, false)
        .await
        .unwrap();
    let mut role_spec = AgentRoleSpec {
        key: format!("coder_{suffix}"),
        name: "Coder v1".to_string(),
        description: "v1".to_string(),
        prompt: "p1".to_string(),
        rules: vec![rule.key.clone()],
        default_harness: Some("mock".to_string()),
        default_model: Some("mock".to_string()),
        ..Default::default()
    };
    let r1 = storage
        .catalog()
        .upsert_role(Some(proj.id), &role_spec, false)
        .await
        .unwrap();
    storage
        .catalog()
        .record_role_revision(r1.id, 1, &role_spec, "v1", Some(owner.id))
        .await
        .unwrap();
    role_spec.name = "Coder v2".to_string();
    storage
        .catalog()
        .upsert_role(Some(proj.id), &role_spec, false)
        .await
        .unwrap();
    let restored = storage
        .catalog()
        .restore_role_revision(r1.id, 1, Some(owner.id))
        .await
        .unwrap();
    assert_eq!(restored.name, "Coder v1");
    assert!(storage.catalog().delete_rule(rule_row.id).await.is_err());

    // 2. 注册本地 Git 仓库
    let repo_row = storage
        .repositories()
        .upsert(&RepositorySpec {
            id: None,
            project_id: proj.id,
            name: format!("repo_{suffix}"),
            repo_url: format!("file://{}", bare_repo.display()),
            default_branch: "main".to_string(),
            work_branch_prefix: "feat/".to_string(),
            credential_id: None,
            local_path: Some(bare_repo.display().to_string()),
        })
        .await
        .unwrap();

    // 3. 构建工作流：节点1(Agent 自循环耗尽转 Human 但先归档产物!) -> 节点2(失败 Task 可手动 pass) -> 节点3(完成)
    let wf_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_foundational_{suffix}"),
        name: "基础能力闭环测试".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata {
            repository_ref: Some(repo_row.name.clone()),
            default_base_branch: Some("main".to_string()),
            ..Default::default()
        },
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            driver: "passthrough".to_string(),
            ..Default::default()
        },
        nodes: vec![
            NodeSpec {
                id: "human_esc".to_string(),
                title: "写入产物并转人工".to_string(),
                kind: NodeKind::Agent {
                    role_ref: Some(role_spec.key.clone()),
                    harness: Some("mock".to_string()),
                    model: Some("mock".to_string()),
                    effort: None,
                    node_prompt: Some("生成草稿 [[mock:write:draft.md:human-draft]]".to_string()),
                    verification: vec![VerificationGate {
                        name: "always_fail".to_string(),
                        commands: vec!["exit 1".to_string()],
                        required: true,
                    }],
                    self_loop: Some(AgentSelfLoopPolicy {
                        enabled: true,
                        max_iterations: 1,
                        on_exhausted: "human".to_string(),
                    }),
                    toolhub_tools: vec![],
                    capability_policy: None,
                    subflow_policy: None,
                    runtime_override: Default::default(),
                },
                enabled: true,
                config: BTreeMap::new(),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: vec![ArtifactContract {
                    name: "draft_md".to_string(),
                    path: "draft.md".to_string(),
                    media_type: Some("text/markdown".to_string()),
                    required: true,
                }],
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy::default(),
                ui: None,
                interaction: Default::default(),
                sandbox: None,
            },
            NodeSpec {
                id: "flaky_gate".to_string(),
                title: "确定性门禁节点".to_string(),
                kind: NodeKind::Task {
                    executor: "shell".to_string(),
                },
                enabled: true,
                config: BTreeMap::from([("command".to_string(), json!("exit 1"))]),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: vec![],
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy::default(),
                ui: None,
                interaction: Default::default(),
                sandbox: None,
            },
            NodeSpec {
                id: "after_pass".to_string(),
                title: "放行后续跑节点".to_string(),
                kind: NodeKind::Task {
                    executor: "shell".to_string(),
                },
                enabled: true,
                config: BTreeMap::from([(
                    "command".to_string(),
                    json!("echo passed-ok > done.txt"),
                )]),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: vec![],
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy::default(),
                ui: None,
                interaction: Default::default(),
                sandbox: None,
            },
        ],
        edges: vec![
            EdgeSpec {
                id: None,
                source: "human_esc".to_string(),
                target: "flaky_gate".to_string(),
                condition: Default::default(),
            },
            EdgeSpec {
                id: None,
                source: "flaky_gate".to_string(),
                target: "after_pass".to_string(),
                condition: Default::default(),
            },
        ],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };

    let wf_row = storage
        .workflows()
        .upsert_workflow(
            Some(proj.id),
            false,
            None,
            "key = 'x'",
            &wf_ir,
            Some(owner.id),
            false,
        )
        .await
        .unwrap();
    let published = storage
        .workflows()
        .publish_workflow(wf_row.id)
        .await
        .unwrap();
    assert_eq!(published.status, "published");
    assert_eq!(published.published_revision, Some(1));

    let snapshot = WorkflowSnapshot {
        workflow: wf_ir,
        roles: BTreeMap::from([(role_spec.key.clone(), role_spec)]),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::from([(rule.key.clone(), rule)]),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let mut run = storage
        .runs()
        .create_run(
            Some(proj.id),
            wf_row.id,
            1,
            None,
            Some(owner.id),
            serde_json::to_value(&snapshot).unwrap(),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    storage
        .runs()
        .set_git_context(run.id, Some(repo_row.id), Some("main"), None, None)
        .await
        .unwrap();
    run = storage.runs().get_by_id(run.id).await.unwrap().unwrap();

    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: format!("fc-w-{suffix}"),
            workspace_base: ws.path().to_path_buf(),
            vault: None,
            max_parallel_nodes: 2,
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );

    // Run 第一段：claim lease -> Git clone+work_branch 就绪 -> human_esc 失败转人工审批 -> 产物必须在审批时可见！
    run = storage
        .runs()
        .claim_specific_run(run.id, &format!("fc-w-{suffix}"), 30)
        .await
        .unwrap()
        .unwrap();
    let out1 = engine
        .execute_run(&run, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out1.status, RunStatus::WaitingApproval);
    let updated_run = storage.runs().get_by_id(run.id).await.unwrap().unwrap();
    assert!(
        updated_run
            .work_branch
            .as_deref()
            .unwrap_or("")
            .starts_with("feat/run-")
    );
    assert!(updated_run.git_commit_sha.is_some());
    let arts = storage
        .artifacts()
        .list_for_run(run.id, true)
        .await
        .unwrap();
    assert!(
        arts.iter()
            .any(|a| a.node_id == "human_esc" && a.relative_path == "draft.md"),
        "转入人工接管审批时必须已提前收集节点产物: {:?}",
        arts
    );

    // 4. 测试 workspace_ops 协同 RPC 队列（查看 diff / 编辑文件）
    let op = storage
        .workspace_ops()
        .enqueue("run", run.id, "diff", json!({}), Some(owner.id))
        .await
        .unwrap();
    let handled = process_pending_workspace_ops(&engine).await.unwrap();
    assert_eq!(handled, 1);
    let done_op = storage
        .workspace_ops()
        .get_by_id(op.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done_op.status, "succeeded");
    assert_eq!(done_op.result.unwrap()["is_git_repo"], json!(true));

    // 5. 批准人工节点 -> flaky_gate 失败 -> pass_failed_node -> after_pass 成功结束
    let apprs = storage.approvals().list_by_run(run.id).await.unwrap();
    let pending = apprs.into_iter().find(|a| a.status == "pending").unwrap();
    storage
        .approvals()
        .decide_with_lock(
            pending.id,
            pending.lock_version,
            "approved",
            "approve",
            None,
            None,
            owner.id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run.id, None).await.unwrap();
    run = storage
        .runs()
        .claim_specific_run(run.id, &format!("fc-w-{suffix}"), 30)
        .await
        .unwrap()
        .unwrap();
    let out2 = engine
        .execute_run(&run, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out2.status, RunStatus::Failed);

    storage
        .runs()
        .pass_failed_node(
            run.id,
            "flaky_gate",
            &["after_pass".to_string()],
            "人工核验通过",
        )
        .await
        .unwrap();
    run = storage
        .runs()
        .claim_specific_run(run.id, &format!("fc-w-{suffix}"), 30)
        .await
        .unwrap()
        .unwrap();
    let out3 = engine
        .execute_run(&run, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out3.status, RunStatus::Succeeded);
}
