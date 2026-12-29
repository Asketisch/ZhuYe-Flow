#![deny(warnings)]
//! 工作流级管理 Agent 与节点双态汇报日志缓存集成测试（全离线：MockHarness + PostgreSQL）。

mod interactive_common;

use std::collections::BTreeMap;

use flow_domain::MANAGER_CACHE_BLOB_REL_PATH;
use flow_protocol::{
    EdgeCondition, EdgeSpec, NodeExecutionPolicy, NodeKind, NodeReportEntry, NodeReportStatus,
    NodeRunStatus, NodeSpec, RunStatus, SandboxSpec, WorkflowIr, WorkflowManagerSpec,
    WorkflowSnapshot,
};
use serde_json::json;
use uuid::Uuid;

use interactive_common::{claim_and_run, edge, make_task, setup_pg_and_engine};

async fn create_and_enqueue(
    storage: &flow_storage::PgStorage,
    proj_id: Uuid,
    owner_id: Uuid,
    wf_ir: WorkflowIr,
) -> (Uuid, Uuid) {
    let wf_row = storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'mgr'",
            &wf_ir,
            Some(owner_id),
            false,
        )
        .await
        .unwrap();
    let snap = WorkflowSnapshot {
        workflow: wf_ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let run = storage
        .runs()
        .create_run(
            Some(proj_id),
            wf_row.id,
            1,
            None,
            Some(owner_id),
            serde_json::to_value(&snap).unwrap(),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    (wf_row.id, run.id)
}

async fn load_cached_reports(
    storage: &flow_storage::PgStorage,
    run_id: Uuid,
) -> Vec<NodeReportEntry> {
    let uri = format!("local://{run_id}/{MANAGER_CACHE_BLOB_REL_PATH}");
    let bytes = storage.blob_store().read_uri(&uri).await.unwrap();
    let text = String::from_utf8(bytes).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<NodeReportEntry>(l).unwrap())
        .collect()
}

fn mock_mgr(prompt: &str, max_interventions: u32) -> WorkflowManagerSpec {
    WorkflowManagerSpec {
        enabled: true,
        harness: Some("mock".to_string()),
        model: Some("mock".to_string()),
        prompt: Some(prompt.to_string()),
        max_interventions,
        ..Default::default()
    }
}

#[tokio::test]
async fn normal_nodes_cache_only_and_manager_activates_once_on_complete_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob = tempfile::tempdir().unwrap();
    let wid = format!("mgr-ok-{}", Uuid::new_v4().simple());
    let (storage, engine, owner, proj) =
        setup_pg_and_engine(ws.path(), blob.path(), &wid, "mgrok").await;

    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_mgr_ok_{}", Uuid::new_v4().simple()),
        name: "Mgr Ok Flow".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![
            make_task(
                "s1",
                "shell",
                BTreeMap::from([("command".to_string(), json!("echo step1-ok"))]),
            ),
            make_task(
                "s2",
                "shell",
                BTreeMap::from([("command".to_string(), json!("echo step2-ok"))]),
            ),
            make_task(
                "s3",
                "shell",
                BTreeMap::from([("command".to_string(), json!("echo step3-ok"))]),
            ),
        ],
        edges: vec![edge("s1", "s2"), edge("s2", "s3")],
        finally_nodes: vec![],
        manager: Some(mock_mgr(
            "[[mock:manager_complete={\"action\":\"complete\",\"reason\":\"全部正常\",\"summary\":\"### 运行正常\",\"next_steps\":[\"观察监控\"]}]]",
            3,
        )),
        capability_policy: None,
        subflow_policy: None,
    };

    let (_, run_id) = create_and_enqueue(&storage, proj, owner, ir).await;
    let out = claim_and_run(&storage, &engine, run_id, &wid).await;
    assert_eq!(out.status, RunStatus::Succeeded);

    let reports = load_cached_reports(&storage, run_id).await;
    assert_eq!(reports.len(), 3);
    assert!(reports.iter().all(|r| r.status == NodeReportStatus::Ok));

    let interventions = storage
        .manager_interventions()
        .list_by_run(run_id)
        .await
        .unwrap();
    assert_eq!(interventions.len(), 1);
    assert_eq!(interventions[0].trigger_kind, "workflow_completed");
    assert_eq!(interventions[0].cached_report_count, 3);
    assert_eq!(
        interventions[0].decision_action.as_deref(),
        Some("complete")
    );
}

#[tokio::test]
async fn static_on_failure_edge_takes_precedence_over_manager_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob = tempfile::tempdir().unwrap();
    let wid = format!("mgr-of-{}", Uuid::new_v4().simple());
    let (storage, engine, owner, proj) =
        setup_pg_and_engine(ws.path(), blob.path(), &wid, "mgrof").await;

    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_mgr_of_{}", Uuid::new_v4().simple()),
        name: "Mgr OnFailure".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![
            make_task(
                "boom",
                "shell",
                BTreeMap::from([("command".to_string(), json!("exit 1"))]),
            ),
            make_task(
                "recover",
                "shell",
                BTreeMap::from([("command".to_string(), json!("echo recovered"))]),
            ),
        ],
        edges: vec![EdgeSpec {
            id: None,
            source: "boom".to_string(),
            target: "recover".to_string(),
            condition: EdgeCondition::OnFailure,
        }],
        finally_nodes: vec![],
        manager: Some(mock_mgr(
            r#"[[mock:manager_complete={"action":"complete","reason":"补偿完成"}]]"#,
            3,
        )),
        capability_policy: None,
        subflow_policy: None,
    };

    let (_, run_id) = create_and_enqueue(&storage, proj, owner, ir).await;
    let out = claim_and_run(&storage, &engine, run_id, &wid).await;
    assert_eq!(out.status, RunStatus::Succeeded);

    let reports = load_cached_reports(&storage, run_id).await;
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].status, NodeReportStatus::Failed);
    assert_eq!(reports[0].handled_by.as_deref(), Some("on_failure_edge"));
    assert_eq!(reports[1].status, NodeReportStatus::Ok);

    let interventions = storage
        .manager_interventions()
        .list_by_run(run_id)
        .await
        .unwrap();
    assert_eq!(interventions.len(), 1);
    assert_eq!(interventions[0].trigger_kind, "workflow_completed");
}

#[tokio::test]
async fn failure_triggers_manager_retry_with_guidance_and_completes_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob = tempfile::tempdir().unwrap();
    let wid = format!("mgr-rt-{}", Uuid::new_v4().simple());
    let (storage, engine, owner, proj) =
        setup_pg_and_engine(ws.path(), blob.path(), &wid, "mgrrt").await;

    let flaky = NodeSpec {
        id: "flaky".to_string(),
        title: "可自愈节点".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some(
                "{% if guidance is defined and guidance %}[[mock:output=healed-{{ guidance }}]]{% else %}[[mock:fail]]{% endif %}".to_string(),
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
        artifact_outputs: vec![],
        join_rule: Default::default(),
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };

    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_mgr_retry_{}", Uuid::new_v4().simple()),
        name: "Mgr Retry".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![
            make_task(
                "prep",
                "shell",
                BTreeMap::from([("command".to_string(), json!("echo prep-done"))]),
            ),
            flaky,
        ],
        edges: vec![edge("prep", "flaky")],
        finally_nodes: vec![],
        manager: Some(mock_mgr(
            r#"[[mock:manager_round_1={"action":"retry_node","target_node_id":"flaky","guidance":"fix-it","reason":"首次失败可重试"}]] [[mock:manager_complete={"action":"complete","reason":"自愈后完成","summary":"ok"}]]"#,
            3,
        )),
        capability_policy: None,
        subflow_policy: None,
    };

    let (_, run_id) = create_and_enqueue(&storage, proj, owner, ir).await;
    let out = claim_and_run(&storage, &engine, run_id, &wid).await;
    assert_eq!(out.status, RunStatus::Succeeded);

    let interventions = storage
        .manager_interventions()
        .list_by_run(run_id)
        .await
        .unwrap();
    assert_eq!(interventions.len(), 2);
    assert_eq!(interventions[0].trigger_kind, "node_failed");
    assert_eq!(
        interventions[0].decision_action.as_deref(),
        Some("retry_node")
    );
    assert_eq!(interventions[0].cached_report_count, 2);
    assert_eq!(interventions[1].trigger_kind, "workflow_completed");
    assert_eq!(
        interventions[1].decision_action.as_deref(),
        Some("complete")
    );

    let node_runs = storage.runs().list_node_runs(run_id).await.unwrap();
    let last_flaky = node_runs.iter().rfind(|n| n.node_id == "flaky").unwrap();
    assert_eq!(last_flaky.status, NodeRunStatus::Succeeded.as_str());
}

#[tokio::test]
async fn manager_budget_exhausted_and_trigger_downstream_workflow_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob = tempfile::tempdir().unwrap();
    let wid = format!("mgr-bg-{}", Uuid::new_v4().simple());
    let (storage, engine, owner, proj) =
        setup_pg_and_engine(ws.path(), blob.path(), &wid, "mgrbg").await;

    // 1) 预算耗尽保护
    let fail_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_mgr_exhaust_{}", Uuid::new_v4().simple()),
        name: "Mgr Exhaust".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![make_task(
            "always_fail",
            "shell",
            BTreeMap::from([("command".to_string(), json!("exit 2"))]),
        )],
        edges: vec![],
        finally_nodes: vec![],
        manager: Some(mock_mgr(
            r#"[[mock:manager={"action":"retry_node","target_node_id":"always_fail","reason":"继续重试"}]]"#,
            1,
        )),
        capability_policy: None,
        subflow_policy: None,
    };
    let (_, fail_run_id) = create_and_enqueue(&storage, proj, owner, fail_ir).await;
    let out_fail = claim_and_run(&storage, &engine, fail_run_id, &wid).await;
    assert_eq!(out_fail.status, RunStatus::Failed);
    let ints = storage
        .manager_interventions()
        .list_by_run(fail_run_id)
        .await
        .unwrap();
    assert_eq!(ints.len(), 2);
    assert_eq!(ints[0].status, "decided");
    assert_eq!(ints[1].status, "budget_exhausted");

    // 2) 终态触发下游工作流
    let downstream_key = format!("wf_next_{}", Uuid::new_v4().simple());
    let downstream_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: downstream_key.clone(),
        name: "Downstream".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![make_task(
            "d1",
            "shell",
            BTreeMap::from([("command".to_string(), json!("echo downstream"))]),
        )],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let _ = storage
        .workflows()
        .upsert_workflow(
            Some(proj),
            false,
            None,
            "key='d'",
            &downstream_ir,
            Some(owner),
            false,
        )
        .await
        .unwrap();

    let mut trig_mgr = mock_mgr(
        &format!(
            r#"[[mock:manager_complete={{"action":"trigger_workflow","next_workflow_key":"{downstream_key}","reason":"启动部署"}}]]"#
        ),
        2,
    );
    trig_mgr.allowed_next_workflows = vec![downstream_key.clone()];
    let upstream_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_up_{}", Uuid::new_v4().simple()),
        name: "Upstream".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![make_task(
            "u1",
            "shell",
            BTreeMap::from([("command".to_string(), json!("echo upstream"))]),
        )],
        edges: vec![],
        finally_nodes: vec![],
        manager: Some(trig_mgr),
        capability_policy: None,
        subflow_policy: None,
    };
    let (_, up_run_id) = create_and_enqueue(&storage, proj, owner, upstream_ir).await;
    let out_up = claim_and_run(&storage, &engine, up_run_id, &wid).await;
    assert_eq!(out_up.status, RunStatus::Succeeded);
    let up_ints = storage
        .manager_interventions()
        .list_by_run(up_run_id)
        .await
        .unwrap();
    assert_eq!(up_ints.len(), 1);
    let triggered_id = up_ints[0].triggered_run_id.expect("应生成下游 Run");
    let child_run = storage
        .runs()
        .get_by_id(triggered_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child_run.parent_run_id, Some(up_run_id));
}
