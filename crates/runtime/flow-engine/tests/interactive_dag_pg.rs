#![deny(warnings)]
//! DAG 交互式暂停与结构化等待输入集成测试（全离线，使用 MockHarness + PostgreSQL）。

mod interactive_common;

use std::collections::BTreeMap;

use flow_protocol::{
    ArtifactContract, InputFieldSpec, InputFieldType, JoinRule, NodeExecutionPolicy, NodeInputSpec,
    NodeInteractionSpec, NodeKind, NodeRunStatus, NodeSpec, RunStatus, SandboxSpec, WorkflowIr,
    WorkflowSnapshot,
};
use serde_json::json;
use uuid::Uuid;

use interactive_common::{claim_and_run, edge, make_task, setup_pg_and_engine};

#[tokio::test]
async fn task_pause_before_after_and_structured_input_guide_self_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let worker_id = format!("idag-w1-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "idag").await;

    let mut plan = make_task(
        "plan",
        "shell",
        BTreeMap::from([(
            "command".to_string(),
            json!(
                "mkdir -p dist && echo 'env={{ env_choice }}:{{ human_input.env_choice }}' > dist/plan.txt"
            ),
        )]),
    );
    plan.artifact_outputs = vec![ArtifactContract {
        name: "plan_doc".to_string(),
        path: "dist/plan.txt".to_string(),
        media_type: Some("text/plain".to_string()),
        required: true,
    }];
    plan.interaction = NodeInteractionSpec {
        pause_before: true,
        pause_after: true,
        before_input: Some(NodeInputSpec {
            prompt: "请指定目标发布环境".to_string(),
            fields: vec![InputFieldSpec {
                name: "env_choice".to_string(),
                label: "目标环境".to_string(),
                field_type: InputFieldType::Select,
                required: true,
                default: None,
                options: vec!["staging".to_string(), "prod".to_string()],
                placeholder: None,
                description: None,
                promote_to_var: true,
            }],
            assignee_roles: vec![],
            assignee_users: vec![],
        }),
        after_input: None,
    };

    // reject_to 故意指向 plan，用来验证对 Agent 触发 `Guide` 时不会误跳回 plan
    let mut impl_node = NodeSpec {
        id: "impl".to_string(),
        title: "Agent 实现".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some(
                "{% if guidance is defined and guidance %}[[mock:write:dist/final.txt:guided-{{ guidance }}]] [[mock:output=done]]{% else %}[[mock:input:reviewer_note:请补充代码审阅要求]]{% endif %}".to_string(),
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
            name: "final_out".to_string(),
            path: "dist/final.txt".to_string(),
            media_type: Some("text/plain".to_string()),
            required: false,
        }],
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy {
            reject_to: Some("plan".to_string()),
            max_reworks: 3,
            max_runs: Some(5),
            ..Default::default()
        },
        ui: None,
        interaction: NodeInteractionSpec {
            pause_before: false,
            pause_after: true,
            before_input: None,
            after_input: None,
        },
        sandbox: None,
    };
    impl_node.policy.max_runs = Some(5);

    let wf_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_pause_input_{}", Uuid::new_v4().simple()),
        name: "Pause & Input DAG".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![plan, impl_node],
        edges: vec![edge("plan", "impl")],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf_row = storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'x'",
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

    // 1) plan 执行前因 before_input 挂起为 WaitingInput
    let out1 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out1.status, RunStatus::WaitingInput);
    let apps1 = storage.approvals().list_by_run(run.id).await.unwrap();
    let p_before = apps1
        .iter()
        .find(|a| a.node_id == "plan" && a.status == "pending")
        .unwrap();
    assert_eq!(p_before.interaction_phase, "before");
    assert_eq!(p_before.interaction_kind, "input");

    storage
        .approvals()
        .resolve_interaction_with_lock(
            p_before.id,
            p_before.lock_version,
            "submitted",
            "submit",
            Some("使用 prod 环境"),
            None,
            Some(&json!({"env_choice": "prod"})),
            owner_id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run.id, None).await.unwrap();

    // 2) plan 执行完成并归档 plan_doc，随后因 pause_after 暂停（保留产出！）
    let out2 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out2.status, RunStatus::Paused);
    let nr_plan = storage.runs().list_node_runs(run.id).await.unwrap();
    assert!(nr_plan.iter().any(|n| n.node_id == "plan"
        && n.status == "paused"
        && n.interaction_phase.as_deref() == Some("after")));
    let arts = storage
        .artifacts()
        .list_for_run(run.id, true)
        .await
        .unwrap();
    assert_eq!(arts.len(), 1);
    assert_eq!(arts[0].name, "plan_doc");

    let apps2 = storage.approvals().list_by_run(run.id).await.unwrap();
    let p_after = apps2
        .iter()
        .find(|a| a.node_id == "plan" && a.status == "pending")
        .unwrap();
    storage
        .approvals()
        .resolve_interaction_with_lock(
            p_after.id,
            p_after.lock_version,
            "continued",
            "continue",
            None,
            None,
            None,
            owner_id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run.id, None).await.unwrap();

    // 3) impl 执行 [[mock:input:...]] 请求人工输入并挂起 WaitingInput；Guide 原地重跑绝不跳回 plan
    let out3 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out3.status, RunStatus::WaitingInput);
    let apps3 = storage.approvals().list_by_run(run.id).await.unwrap();
    let impl_app = apps3
        .iter()
        .find(|a| a.node_id == "impl" && a.status == "pending")
        .unwrap();
    storage
        .approvals()
        .resolve_interaction_with_lock(
            impl_app.id,
            impl_app.lock_version,
            "guided",
            "guide",
            Some("focus-edge-cases"),
            None,
            Some(&json!({"reviewer_note": "check-auth"})),
            owner_id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run.id, None).await.unwrap();

    // 4) impl 重跑并命中 pause_after；验证 plan 未被重置且保留 TokenUsage
    let out4 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out4.status, RunStatus::Paused);
    let nrs4 = storage.runs().list_node_runs(run.id).await.unwrap();
    assert_eq!(nrs4.iter().filter(|n| n.node_id == "plan").count(), 1);
    let impl_latest = nrs4.iter().rfind(|n| n.node_id == "impl").unwrap();
    assert_eq!(impl_latest.status, NodeRunStatus::Paused.as_str());
    assert!(out4.usage.input_tokens + out4.usage.output_tokens > 0);

    // 5) 放行 impl_after，整个 Run 收敛为 Succeeded
    let apps4 = storage.approvals().list_by_run(run.id).await.unwrap();
    let impl_after = apps4
        .iter()
        .find(|a| a.node_id == "impl" && a.status == "pending")
        .unwrap();
    storage
        .approvals()
        .resolve_interaction_with_lock(
            impl_after.id,
            impl_after.lock_version,
            "continued",
            "continue",
            None,
            None,
            None,
            owner_id,
        )
        .await
        .unwrap();
    storage.runs().requeue_run(run.id, None).await.unwrap();

    let out5 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out5.status, RunStatus::Succeeded);
    let all_arts = storage
        .artifacts()
        .list_for_run(run.id, true)
        .await
        .unwrap();
    assert!(
        all_arts
            .iter()
            .any(|a| a.name == "final_out" && !a.is_stale)
    );
}
