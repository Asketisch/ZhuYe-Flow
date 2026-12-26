#![deny(warnings)]
//! 动态能力扩展与独立造工具工作流全闭环集成测试（全离线：MockHarness + 真实 PostgreSQL）。
//!
//! 覆盖：
//! 1. `wait_and_resume` 完整链路：原 Run 挂起(`waiting_capability`) -> 独立造工具工作流开发/沙箱测试/人工发布确认/入库 -> 自动热加载新工具并唤醒原 Run 续跑成功；
//! 2. 造工具失败兜底：独立造工具失败时自动把原 Run 平滑转为 `waiting_approval`，防止永久僵死；
//! 3. ToolHub 复用短路：已有稳定工具直接热挂载唤醒，不重复触发造工具工作流。

mod interactive_common;

use std::collections::BTreeMap;

use flow_engine::capability_forge::reconcile_completed_forge_run;
use flow_engine::toolhub_publish::reconcile_hot_reuse_wakeup;
use flow_protocol::{
    CapabilityExtensionMode, CapabilityExtensionPolicy, JoinRule, NodeExecutionPolicy, NodeKind,
    NodeSpec, RunStatus, SandboxSpec, ToolHubSpec, WorkflowIr, WorkflowSnapshot,
};
use flow_storage::UpsertToolHubParams;
use serde_json::json;
use uuid::Uuid;

use interactive_common::{claim_and_run, edge, make_task, setup_pg_and_engine};

fn local_sandbox() -> SandboxSpec {
    SandboxSpec {
        driver: "passthrough".to_string(),
        ..SandboxSpec::default()
    }
}

fn build_mock_forge_workflow(wf_key: &str, tool_key: &str, fail_build: bool) -> WorkflowIr {
    let tool_toml = format!(
        r#"key = "{tool_key}"
name = "CSV 简报组装器"
version = "1.0.0"
description = "将输入列表组装为 Markdown 简报"
category = "assembly"
risk_level = "low"

[runtime]
runtime_kind = "script"
language = "python"
entrypoint_code = """
import json, sys
data = json.loads(sys.stdin.read() or "{{}}")
items = data.get("items", [])
print(json.dumps({{"brief": "ITEMS:" + ",".join(items)}}, ensure_ascii=False))
"""

[[test_cases]]
name = "basic"
input = {{ items = ["a", "b"] }}
expect_ok = true
expect_text_contains = ["ITEMS:a,b"]
"#
    );
    let build_node = if fail_build {
        make_task(
            "build_tool",
            "shell",
            BTreeMap::from([("command".to_string(), json!("exit 1"))]),
        )
    } else {
        let cmd = format!(
            "mkdir -p .toolhub-build/{tool_key} && cat <<'EOF' > .toolhub-build/{tool_key}/tool.toml\n{tool_toml}EOF"
        );
        make_task(
            "build_tool",
            "shell",
            BTreeMap::from([("command".to_string(), json!(cmd))]),
        )
    };
    let verify_node = make_task(
        "verify_tool",
        "toolhub_verify",
        BTreeMap::from([(
            "manifest_path".to_string(),
            json!(format!(".toolhub-build/{tool_key}/tool.toml")),
        )]),
    );
    let approve_publish = NodeSpec {
        id: "approve_publish".to_string(),
        title: "发布入 ToolHub 确认".to_string(),
        kind: NodeKind::Approval {
            prompt: "请确认是否将验证通过的新工具发布入库".to_string(),
            assignee_roles: vec![],
            assignee_users: vec![],
            reject_to: None,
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
    let publish_node = make_task(
        "publish_tool",
        "toolhub_publish",
        BTreeMap::from([(
            "manifest_path".to_string(),
            json!(format!(".toolhub-build/{tool_key}/tool.toml")),
        )]),
    );
    WorkflowIr {
        schema_version: "v1".to_string(),
        key: wf_key.to_string(),
        name: "Mock Tool Forge".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: local_sandbox(),
        nodes: vec![build_node, verify_node, approve_publish, publish_node],
        edges: vec![
            edge("build_tool", "verify_tool"),
            edge("verify_tool", "approve_publish"),
            edge("approve_publish", "publish_tool"),
        ],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
    }
}

fn build_origin_workflow(wf_key: &str, forge_key: &str, prompt: String) -> WorkflowIr {
    let agent_node = NodeSpec {
        id: "solve".to_string(),
        title: "业务分析节点".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some(prompt),
            verification: vec![],
            self_loop: None,
            toolhub_tools: vec![],
            capability_policy: None,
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
    WorkflowIr {
        schema_version: "v1".to_string(),
        key: wf_key.to_string(),
        name: "Origin Workflow".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: local_sandbox(),
        nodes: vec![agent_node],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: Some(CapabilityExtensionPolicy {
            enabled: true,
            default_mode: CapabilityExtensionMode::WaitAndResume,
            max_requests_per_run: 2,
            forge_workflow_key: forge_key.to_string(),
            auto_publish_on_green: None,
            skip_plan_approval_for_low_risk: None,
        }),
    }
}

async fn create_origin_run(
    storage: &flow_storage::PgStorage,
    proj_id: Uuid,
    owner_id: Uuid,
    ir: WorkflowIr,
) -> Uuid {
    let wf = storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'origin'",
            &ir,
            Some(owner_id),
            true,
        )
        .await
        .unwrap();
    let snap = WorkflowSnapshot {
        workflow: ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        frozen_at: chrono::Utc::now(),
    };
    storage
        .runs()
        .create_run(
            Some(proj_id),
            wf.id,
            1,
            None,
            Some(owner_id),
            json!(snap),
            json!({}),
            json!({}),
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn tool_forge_wait_and_resume_full_lifecycle_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let worker_id = format!("tforge-w1-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "tforge").await;

    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    let forge_key = format!("forge_wf_{suffix}");
    let tool_key = format!("csv-brief-{suffix}");
    let forge_ir = build_mock_forge_workflow(&forge_key, &tool_key, false);
    storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'forge'",
            &forge_ir,
            Some(owner_id),
            true,
        )
        .await
        .unwrap();

    let req_json = json!({
        "title": "需要 CSV 简报组装工具",
        "problem_statement": "需要把多条数据动态组装为规范简报",
        "desired_tool_key": tool_key,
        "suggested_runtime": "script",
        "mode": "wait_and_resume"
    });
    let prompt_tpl = format!(
        "{{% if guidance is defined and guidance %}}[[mock:call_toolhub={tool_key}:{{\"items\":[\"alpha\",\"beta\"]}}]] [[mock:output=resumed-with-tool]]{{% else %}}[[mock:request_tool={req_json}]]{{% endif %}}"
    );
    let origin_run_id = create_origin_run(
        &storage,
        proj_id,
        owner_id,
        build_origin_workflow(&format!("origin_wf_{suffix}"), &forge_key, prompt_tpl),
    )
    .await;

    // 1) 原 Run 触发造工具请求 -> 挂起为 WaitingCapability
    let out1 = claim_and_run(&storage, &engine, origin_run_id, &worker_id).await;
    assert_eq!(out1.status, RunStatus::WaitingCapability);

    let reqs = storage
        .capability_requests()
        .list_for_origin_run(origin_run_id)
        .await
        .unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].status, "forging");
    let forge_run_id = reqs[0].forge_run_id.expect("应已触发独立造工具 Run");

    // 2) 造工具 Run 执行：构建 -> 确定性测试 -> 停在人工发布确认关口
    let f_out1 = claim_and_run(&storage, &engine, forge_run_id, &worker_id).await;
    assert_eq!(
        f_out1.status,
        RunStatus::WaitingApproval,
        "forge err: {:?}",
        f_out1.error
    );

    let approvals = storage.approvals().list_by_run(forge_run_id).await.unwrap();
    assert_eq!(approvals.len(), 1);
    storage
        .approvals()
        .decide_with_lock(
            approvals[0].id,
            approvals[0].lock_version,
            "approved",
            "approve",
            Some("准予发布入 ToolHub"),
            None,
            owner_id,
        )
        .await
        .unwrap();
    storage
        .runs()
        .requeue_run(forge_run_id, None)
        .await
        .unwrap();

    // 3) 恢复造工具 Run -> 发布入 ToolHub -> 成功结束
    let f_out2 = claim_and_run(&storage, &engine, forge_run_id, &worker_id).await;
    assert_eq!(f_out2.status, RunStatus::Succeeded);
    let saved_tool = storage
        .toolhub()
        .get_by_key(Some(proj_id), &tool_key)
        .await
        .unwrap()
        .expect("工具必须已发布入 ToolHub");
    assert_eq!(saved_tool.status, "published");

    // 4) Worker 后置联动：热加载新工具至原 Run 快照并唤醒续跑
    let forge_row = storage
        .runs()
        .get_by_id(forge_run_id)
        .await
        .unwrap()
        .unwrap();
    reconcile_completed_forge_run(&engine, &forge_row, &f_out2).await;

    let woke_origin = storage
        .runs()
        .get_by_id(origin_run_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(woke_origin.status, "queued");
    assert!(
        woke_origin.workflow_snapshot["toolhub_tools"]
            .get(&tool_key)
            .is_some(),
        "新工具应已热注入原 Run 快照"
    );

    // 5) 原 Run 自动唤醒后调用热加载的 ToolHub 工具并成功完成
    let out2 = claim_and_run(&storage, &engine, origin_run_id, &worker_id).await;
    assert_eq!(out2.status, RunStatus::Succeeded);
}

#[tokio::test]
async fn tool_forge_failure_fallback_and_reuse_hot_wakeup_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let worker_id = format!("tforge-w2-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "tforge2").await;

    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    let bad_forge_key = format!("bad_forge_{suffix}");
    let fail_forge_ir =
        build_mock_forge_workflow(&bad_forge_key, &format!("bad-tool-{suffix}"), true);
    storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'bad'",
            &fail_forge_ir,
            Some(owner_id),
            true,
        )
        .await
        .unwrap();

    // A) 造工具失败 -> 原 Run 平滑回退为 WaitingApproval，绝不永久挂起
    let req_fail = json!({
        "title": "会失败的工具需求",
        "problem_statement": "测试失败兜底转审批",
        "desired_tool_key": format!("bad-tool-{suffix}"),
        "mode": "wait_and_resume"
    });
    let run_fail_id = create_origin_run(
        &storage,
        proj_id,
        owner_id,
        build_origin_workflow(
            &format!("origin_fail_{suffix}"),
            &bad_forge_key,
            format!("[[mock:request_tool={req_fail}]]"),
        ),
    )
    .await;
    let o1 = claim_and_run(&storage, &engine, run_fail_id, &worker_id).await;
    assert_eq!(o1.status, RunStatus::WaitingCapability);
    let forge_id = storage
        .capability_requests()
        .list_for_origin_run(run_fail_id)
        .await
        .unwrap()[0]
        .forge_run_id
        .unwrap();
    let f_res = claim_and_run(&storage, &engine, forge_id, &worker_id).await;
    assert_eq!(f_res.status, RunStatus::Failed);
    let f_row = storage.runs().get_by_id(forge_id).await.unwrap().unwrap();
    reconcile_completed_forge_run(&engine, &f_row, &f_res).await;

    let origin_after = storage
        .runs()
        .get_by_id(run_fail_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(origin_after.status, "waiting_approval");
    let fallback_approvals = storage.approvals().list_by_run(run_fail_id).await.unwrap();
    assert_eq!(fallback_approvals.len(), 1);

    // B) ToolHub 已有已发布工具时直接热复用，不重复触发造工具 Run
    let reuse_key = format!("existing-echo-{suffix}");
    let existing_spec: ToolHubSpec = serde_json::from_value(json!({
        "key": reuse_key,
        "name": "已有 Echo 工具",
        "version": "1.0.0",
        "description": "直接复用验证",
        "category": "utility",
        "readonly": true,
        "shared": true,
        "runtime": {
            "runtime_kind": "script",
            "language": "python",
            "entrypoint_code": "import sys; print(sys.stdin.read() or '{}')"
        },
        "test_cases": [{ "name": "t1", "input": { "ok": true }, "expect_ok": true, "expect_text_contains": ["true"] }]
    }))
    .unwrap();
    storage
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: Some(proj_id),
            spec: &existing_spec,
            artifact_uri: None,
            artifact_sha256: None,
            test_report: json!({}),
            changelog: "init",
            source_run_id: None,
            actor_id: Some(owner_id),
            is_builtin: false,
            publish_now: true,
        })
        .await
        .unwrap();

    let req_reuse = json!({
        "title": "尝试复用已有工具",
        "problem_statement": "复用 existing-echo",
        "desired_tool_key": reuse_key,
        "mode": "wait_and_resume"
    });
    let run_reuse_id = create_origin_run(
        &storage,
        proj_id,
        owner_id,
        build_origin_workflow(
            &format!("origin_reuse_{suffix}"),
            &bad_forge_key,
            format!(
                "{{% if guidance is defined and guidance %}}[[mock:call_toolhub={reuse_key}:{{\"hi\":1}}]] [[mock:output=reused-ok]]{{% else %}}[[mock:request_tool={req_reuse}]]{{% endif %}}"
            ),
        ),
    )
    .await;
    let r1 = claim_and_run(&storage, &engine, run_reuse_id, &worker_id).await;
    assert_eq!(r1.status, RunStatus::WaitingCapability);
    let req_rows = storage
        .capability_requests()
        .list_for_origin_run(run_reuse_id)
        .await
        .unwrap();
    assert_eq!(req_rows[0].status, "reused");
    assert!(req_rows[0].forge_run_id.is_none());

    let reuse_run_row = storage
        .runs()
        .get_by_id(run_reuse_id)
        .await
        .unwrap()
        .unwrap();
    reconcile_hot_reuse_wakeup(&engine, &reuse_run_row).await;
    let r2 = claim_and_run(&storage, &engine, run_reuse_id, &worker_id).await;
    assert_eq!(
        r2.status,
        RunStatus::Succeeded,
        "reuse r2 err: {:?}",
        r2.error
    );
}
