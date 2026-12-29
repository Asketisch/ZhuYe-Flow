#![deny(warnings)]
//! `flow-engine` PostgreSQL 端到端集成测试（完全离线，使用 Mock + ZhuYe mock）。

use std::collections::BTreeMap;
use std::sync::Arc;

use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::{
    ArtifactContract, EdgeCondition, EdgeSpec, JoinRule, NodeExecutionPolicy, NodeKind, NodeSpec,
    RunStatus, SandboxSpec, WorkflowIr, WorkflowSnapshot,
};
use flow_storage::{PgStorage, StorageConfig};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use flow_engine::{EngineConfig, WorkflowEngine};

fn pg_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".to_string()
    })
}

fn task_node(id: &str, executor: &str, config: BTreeMap<String, serde_json::Value>) -> NodeSpec {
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
        interaction: Default::default(),
        sandbox: None,
    }
}

#[tokio::test]
async fn engine_runs_branching_approval_rework_stale_and_finally_end_to_end() {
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
            &format!("eng_{suffix}@zhuye.dev"),
            "EngineTester",
            "dummy_hash",
            "platform_admin",
        )
        .await
        .unwrap();
    let proj = storage
        .projects()
        .create_project(&format!("proj_{suffix}"), "Engine Test", "", owner.id)
        .await
        .unwrap();

    // 构建包含：条件路由 + Agent(mock) + 产物输出 + Approval 驳回返工 + Join + finally_nodes 的完整 DAG
    let mut n_route = task_node(
        "router",
        "transform",
        BTreeMap::from([("route".to_string(), json!(["path_fast"]))]),
    );
    n_route
        .inject_variables
        .insert("marker_file".to_string(), json!("reports/spec.md"));

    let mut n_fast = NodeSpec {
        id: "fast_agent".to_string(),
        title: "快速实现".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some(
                "生成文件 [[mock:write:reports/spec.md:draft-v1]] [[mock:output=built]]"
                    .to_string(),
            ),
            verification: vec![],
            self_loop: None,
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
            name: "spec_doc".to_string(),
            path: "reports/spec.md".to_string(),
            media_type: Some("text/markdown".to_string()),
            required: true,
        }],
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy {
            max_reworks: 2,
            ..Default::default()
        },
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };
    n_fast.config.insert("k".to_string(), json!("v"));

    let n_slow = task_node(
        "slow_branch",
        "shell",
        BTreeMap::from([("command".to_string(), json!("echo should_skip"))]),
    );

    let n_zhuye = NodeSpec {
        id: "zhuye_audit".to_string(),
        title: "ZhuYe 原生审校".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("zhuye".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some("审校 {{ marker_file }}".to_string()),
            verification: vec![],
            self_loop: None,
            toolhub_tools: vec![],
            capability_policy: None,
            subflow_policy: None,
            runtime_override: Default::default(),
        },
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: JoinRule::NoneFailedMinOneSuccess,
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };

    let n_approve = NodeSpec {
        id: "human_gate".to_string(),
        title: "发布确认".to_string(),
        kind: NodeKind::Approval {
            prompt: "请确认产物 {{ marker_file }}".to_string(),
            assignee_roles: vec!["owner".to_string()],
            assignee_users: vec![owner.id],
            reject_to: Some("fast_agent".to_string()),
        },
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };

    let mut n_finally = task_node(
        "cleanup",
        "shell",
        BTreeMap::from([(
            "command".to_string(),
            json!("echo status={{ _workflow_status }} > finally_ran.txt"),
        )]),
    );
    n_finally.artifact_outputs.push(ArtifactContract {
        name: "finally_marker".to_string(),
        path: "finally_ran.txt".to_string(),
        media_type: Some("text/plain".to_string()),
        required: true,
    });

    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_{suffix}"),
        name: "Engine E2E".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            driver: "passthrough".to_string(),
            ..Default::default()
        },
        nodes: vec![n_route, n_fast, n_slow, n_zhuye, n_approve],
        edges: vec![
            EdgeSpec {
                id: Some("e1".into()),
                source: "router".into(),
                target: "fast_agent".into(),
                condition: EdgeCondition::RouteLabel {
                    values: vec!["path_fast".into()],
                },
            },
            EdgeSpec {
                id: Some("e2".into()),
                source: "router".into(),
                target: "slow_branch".into(),
                condition: EdgeCondition::Default,
            },
            EdgeSpec {
                id: Some("e3".into()),
                source: "fast_agent".into(),
                target: "zhuye_audit".into(),
                condition: EdgeCondition::OnSuccess,
            },
            EdgeSpec {
                id: Some("e4".into()),
                source: "slow_branch".into(),
                target: "zhuye_audit".into(),
                condition: EdgeCondition::OnSuccess,
            },
            EdgeSpec {
                id: Some("e5".into()),
                source: "zhuye_audit".into(),
                target: "human_gate".into(),
                condition: EdgeCondition::OnSuccess,
            },
        ],
        finally_nodes: vec![n_finally],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };

    let wf_row = storage
        .workflows()
        .upsert_workflow(Some(proj.id), false, None, "", &ir, Some(owner.id), true)
        .await
        .unwrap();

    let snap = WorkflowSnapshot {
        workflow: ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let created_run = storage
        .runs()
        .create_run(
            Some(proj.id),
            wf_row.id,
            1,
            None,
            Some(owner.id),
            json!(snap),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();

    let engine = WorkflowEngine::new(
        storage.clone(),
        EngineConfig {
            worker_id: "worker-test-1".to_string(),
            workspace_base: ws.path().to_path_buf(),
            vault: None,
            max_parallel_nodes: 4,
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );

    // 1. 首次认领运行：到达 human_gate 并挂起为 WaitingApproval（按 run_id 精确认领，避免共享库残留过期租约干扰）
    let run1 = storage
        .runs()
        .claim_specific_run(created_run.id, "worker-test-1", 60)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run1.id, created_run.id);
    let out1 = engine
        .execute_run(&run1, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out1.status, RunStatus::WaitingApproval);

    let nr1 = storage.runs().list_node_runs(run1.id).await.unwrap();
    assert!(
        nr1.iter()
            .any(|r| r.node_id == "slow_branch" && r.status == "skipped")
    );
    let arts1 = storage
        .artifacts()
        .list_for_run(run1.id, true)
        .await
        .unwrap();
    assert_eq!(arts1.len(), 1);
    assert!(!arts1[0].is_stale);

    // 2. 驳回打回至 fast_agent 并验证 stale 与返工上下文
    let pending_app = storage
        .approvals()
        .list_by_run(run1.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.status == "pending")
        .unwrap();
    storage
        .approvals()
        .decide_with_lock(
            pending_app.id,
            pending_app.lock_version,
            "rejected",
            "reject",
            Some("补充更完整章节"),
            None,
            owner.id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run1.id, None).await.unwrap();

    let run2 = storage
        .runs()
        .claim_specific_run(run1.id, "worker-test-1", 60)
        .await
        .unwrap()
        .unwrap();
    let out2 = engine
        .execute_run(&run2, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out2.status, RunStatus::WaitingApproval);

    // 旧产物应标为 stale，且已产生第 2 份新产物
    let arts2 = storage
        .artifacts()
        .list_for_run(run1.id, true)
        .await
        .unwrap();
    assert_eq!(arts2.len(), 2);
    assert_eq!(arts2.iter().filter(|a| a.is_stale).count(), 1);
    assert_eq!(arts2.iter().filter(|a| !a.is_stale).count(), 1);

    let refreshed_run2 = storage.runs().get_by_id(run1.id).await.unwrap().unwrap();
    assert_eq!(
        refreshed_run2.variables.get("rework_reason").unwrap(),
        &json!("补充更完整章节")
    );

    // 3. 第二次审批通过并执行 finally_nodes 收尾
    let pending_app2 = storage
        .approvals()
        .list_by_run(run1.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.status == "pending")
        .unwrap();
    storage
        .approvals()
        .decide_with_lock(
            pending_app2.id,
            pending_app2.lock_version,
            "approved",
            "approve",
            Some("符合上线标准"),
            None,
            owner.id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run1.id, None).await.unwrap();

    let run3 = storage
        .runs()
        .claim_specific_run(run1.id, "worker-test-1", 60)
        .await
        .unwrap()
        .unwrap();
    let out3 = engine
        .execute_run(&run3, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out3.status, RunStatus::Succeeded);

    let arts3 = storage
        .artifacts()
        .list_for_run(run1.id, false)
        .await
        .unwrap();
    let finally_art = arts3
        .iter()
        .find(|a| a.node_id == "cleanup" && a.name == "finally_marker")
        .expect("finally_nodes 产物应归档");
    let finally_bytes = storage
        .blob_store()
        .read_uri(&finally_art.storage_uri)
        .await
        .unwrap();
    let finally_text = String::from_utf8(finally_bytes).unwrap();
    assert!(finally_text.contains("status=succeeded"));

    // 默认即用即销毁沙盒在 Run 终态后必须自动清理目录与状态
    let eph_dir = ws
        .path()
        .join("sandboxes")
        .join("ephemeral")
        .join(format!("run_{}", run1.id));
    assert!(
        !eph_dir.exists(),
        "即用即销毁沙盒目录应在 Run 结束后自动删除"
    );
    let sbx = storage
        .sandboxes()
        .get_for_run(run1.id)
        .await
        .unwrap()
        .expect("Run 应关联沙盒记录");
    assert_eq!(sbx.mode, "ephemeral");
    assert_eq!(sbx.status, "destroyed");
}
