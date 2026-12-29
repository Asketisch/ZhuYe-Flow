#![deny(warnings)]
//! DAG 动态 jump_to、子图变量清理与人工绕过 max_reworks 跳转集成测试（全离线）。

mod interactive_common;

use std::collections::BTreeMap;

use flow_domain::{cleanup_reset_subgraph_variables, compute_jump_impact};
use flow_protocol::{
    ArtifactContract, JoinRule, NodeExecutionPolicy, NodeInteractionSpec, NodeKind, NodeSpec,
    RunStatus, SandboxSpec, WorkflowIr, WorkflowSnapshot, WorkspaceJumpPolicy,
};
use flow_storage::ApplyJumpParams;
use serde_json::json;
use uuid::Uuid;

use interactive_common::{claim_and_run, edge, make_task, setup_pg_and_engine};

#[tokio::test]
async fn dynamic_jump_to_cleans_subgraph_vars_and_bypasses_max_reworks_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let worker_id = format!("idag-w2-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "irew").await;

    // 菱形分支 DAG: prep -> branch_a -> review_a -> join_end；并行分支 branch_b -> join_end
    let mut prep = make_task(
        "prep",
        "shell",
        BTreeMap::from([(
            "command".to_string(),
            json!(
                "mkdir -p out && echo '{{ human_guidance | default(\"first-pass\") }}' > out/prep.txt"
            ),
        )]),
    );
    prep.artifact_outputs = vec![ArtifactContract {
        name: "prep_art".to_string(),
        path: "out/prep.txt".to_string(),
        media_type: Some("text/plain".to_string()),
        required: true,
    }];

    let mut branch_b = make_task(
        "branch_b",
        "shell",
        BTreeMap::from([(
            "command".to_string(),
            json!("mkdir -p out && echo parallel-ok > out/b.txt"),
        )]),
    );
    branch_b.artifact_outputs = vec![ArtifactContract {
        name: "b_art".to_string(),
        path: "out/b.txt".to_string(),
        media_type: Some("text/plain".to_string()),
        required: true,
    }];

    let branch_a = make_task(
        "branch_a",
        "transform",
        BTreeMap::from([("outputs".to_string(), json!({"stage": "a-done"}))]),
    );

    let review_a = NodeSpec {
        id: "review_a".to_string(),
        title: "动态回跳审查".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some(
                "{% if rework_reason is defined and rework_reason %}[[mock:output=review-ok]]{% else %}[[mock:rework:prep:上游数据需补齐]]{% endif %}".to_string(),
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
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy {
            max_reworks: 1,
            allowed_jump_targets: vec!["prep".to_string()],
            ..Default::default()
        },
        ui: None,
        interaction: NodeInteractionSpec::default(),
        sandbox: None,
    };

    let join_end = NodeSpec {
        id: "join_end".to_string(),
        title: "汇合".to_string(),
        kind: NodeKind::Join,
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: JoinRule::AllSuccess,
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: NodeInteractionSpec::default(),
        sandbox: None,
    };

    let wf_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_dyn_jump_{}", Uuid::new_v4().simple()),
        name: "Dynamic Jump DAG".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![prep, branch_a, branch_b, review_a, join_end],
        edges: vec![
            edge("prep", "branch_a"),
            edge("branch_a", "review_a"),
            edge("prep", "branch_b"),
            edge("review_a", "join_end"),
            edge("branch_b", "join_end"),
        ],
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
        workflow: wf_ir.clone(),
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

    let out1 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out1.status, RunStatus::Succeeded);
    let arts = storage
        .artifacts()
        .list_for_run(run.id, true)
        .await
        .unwrap();
    assert_eq!(
        arts.iter()
            .filter(|a| a.name == "prep_art" && a.is_stale)
            .count(),
        1
    );
    assert_eq!(
        arts.iter()
            .filter(|a| a.name == "prep_art" && !a.is_stale)
            .count(),
        1
    );

    // 停态人工跳转回 branch_a：绕过 max_reworks 且仅重置 branch_a->review_a->join_end，保留并行 branch_b
    let reset_set = compute_jump_impact(&wf_ir, "branch_a");
    let reset_ids: Vec<String> = reset_set.iter().cloned().collect();
    assert!(!reset_ids.contains(&"branch_b".to_string()));
    assert!(!reset_ids.contains(&"prep".to_string()));

    let jumped = storage
        .runs()
        .apply_jump_on_idle_run(ApplyJumpParams {
            run_id: run.id,
            from_node_id: Some("review_a"),
            target_node_id: "branch_a",
            reset_ids: &reset_ids,
            reason: "人工回跳 branch_a",
            feedback: Some("manual-override"),
            inputs: &BTreeMap::new(),
            variables_patch: &BTreeMap::new(),
            workspace_policy: WorkspaceJumpPolicy::Keep,
            actor_user_id: Some(owner_id),
        })
        .await
        .unwrap();
    assert_eq!(jumped.status, "queued");
    assert_eq!(jumped.variables["_manual_jump_count"], json!(1));

    let mut vars_map: BTreeMap<String, serde_json::Value> =
        serde_json::from_value(jumped.variables.clone()).unwrap();
    cleanup_reset_subgraph_variables(&mut vars_map, &wf_ir, &reset_set);
    assert!(vars_map["nodes"].get("branch_b").is_some());

    let out2 = claim_and_run(&storage, &engine, run.id, &worker_id).await;
    assert_eq!(out2.status, RunStatus::Succeeded);
}
