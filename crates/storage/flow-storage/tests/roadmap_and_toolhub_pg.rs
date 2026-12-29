//! 演进路线图与 ToolHub 存储层 PostgreSQL 集成回归测试（覆盖 017–026 迁移与安全约束）。

use flow_protocol::{ToolHubSpec, ToolRuntimeSpec};
use flow_storage::{
    PgStorage, StorageConfig, StorageError, ToolHubListFilter, UpsertToolHubParams,
};
use serde_json::json;
use uuid::Uuid;

fn test_db_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".into())
}

#[tokio::test]
async fn roadmap_and_toolhub_pg_constraints_and_isolation() {
    let tmp = std::env::temp_dir().join(format!("zf-rm-blob-{}", Uuid::new_v4()));
    let cfg = StorageConfig {
        database_url: test_db_url(),
        artifact_root_dir: tmp.clone(),
    };
    let Ok(store) = PgStorage::connect(&cfg).await else {
        eprintln!("跳过 PG 集成测试：无法连接 {}", cfg.database_url);
        return;
    };
    store.migrate().await.expect("数据库迁移 001..026 应成功");

    let uniq = Uuid::new_v4().simple().to_string();
    let user = store
        .users()
        .create_user(&format!("rm-{uniq}@example.com"), "测试员", "hash", "user")
        .await
        .unwrap();
    let proj_a = store
        .projects()
        .create_project(&format!("rm-a-{uniq}"), "项目A", "", user.id)
        .await
        .unwrap();
    let proj_b = store
        .projects()
        .create_project(&format!("rm-b-{uniq}"), "项目B", "", user.id)
        .await
        .unwrap();

    // 1. 验证 ToolHub 不可变版本冲突与 list_tools 优先级（项目私有 > 全局内置 > 跨项目共享）
    let mut spec = ToolHubSpec {
        key: format!("tool-{uniq}"),
        name: "测试工具".to_string(),
        description: format!("100%-{uniq} 匹配测试"),
        version: "1.0.0".to_string(),
        category: "data".to_string(),
        tags: vec!["test".to_string()],
        status: flow_protocol::ToolHubStatus::Published,
        risk_level: flow_protocol::ToolRiskLevel::Low,
        readonly: true,
        input_schema: json!({ "type": "object" }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Script {
            language: flow_protocol::ScriptLanguage::Python,
            entrypoint_code: "print('{}')".to_string(),
            files: std::collections::BTreeMap::new(),
            timeout_secs: 10,
        },
        test_cases: vec![],
        export_as_mcp: false,
        shared: true,
    };
    store
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: Some(proj_a.id),
            spec: &spec,
            artifact_uri: None,
            artifact_sha256: None,
            test_report: json!({}),
            changelog: "init",
            source_run_id: None,
            actor_id: Some(user.id),
            is_builtin: false,
            publish_now: true,
        })
        .await
        .unwrap();

    // 相同版本号不同 spec 内容必须返回 Conflict
    spec.description = "试图覆盖不可变版本".to_string();
    let overwrite_err = store
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: Some(proj_a.id),
            spec: &spec,
            artifact_uri: None,
            artifact_sha256: None,
            test_report: json!({}),
            changelog: "overwrite",
            source_run_id: None,
            actor_id: Some(user.id),
            is_builtin: false,
            publish_now: true,
        })
        .await;
    assert!(matches!(overwrite_err, Err(StorageError::Conflict(_))));

    // LIKE 通配符转义不应误匹配其他工具
    let like_q = format!("100%-{uniq}");
    let like_hits = store
        .toolhub()
        .list_tools(ToolHubListFilter {
            project_id: Some(proj_a.id),
            query: Some(&like_q),
            published_only: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(like_hits.len(), 1);
    let miss_q = format!("___%-{uniq}");
    let pct_miss = store
        .toolhub()
        .list_tools(ToolHubListFilter {
            project_id: Some(proj_a.id),
            query: Some(&miss_q),
            published_only: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(pct_miss.is_empty());

    // 2. 验证 IssuesRepo 创建/更新同步 assignee_type 与澄清卡片防覆写 Conflict
    let issue_a = store
        .issues()
        .create(
            proj_a.id,
            "需求A",
            "描述",
            "medium",
            None,
            None,
            None,
            Some(user.id),
            Some(user.id),
        )
        .await
        .unwrap();
    let issue_b = store
        .issues()
        .create(
            proj_b.id,
            "需求B",
            "描述",
            "medium",
            None,
            None,
            None,
            None,
            Some(user.id),
        )
        .await
        .unwrap();
    let q_comment = store
        .issues()
        .add_comment_with_question(
            issue_a.id,
            Some(user.id),
            "请确认",
            Some(&json!({ "title": "Q", "questions": [] })),
        )
        .await
        .unwrap();
    store
        .issues()
        .answer_question_comment(q_comment.id, &json!({ "answers": { "a": 1 } }), user.id)
        .await
        .unwrap();
    let dup_ans = store
        .issues()
        .answer_question_comment(q_comment.id, &json!({ "answers": { "a": 2 } }), user.id)
        .await;
    assert!(matches!(dup_ans, Err(StorageError::Conflict(_))));

    // 3. 验证 PM 视图跨项目成员约束与删除
    let cycle = store
        .pm_views()
        .create_cycle(
            proj_a.id,
            "Sprint 1",
            "",
            chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 6, 14).unwrap(),
            Some(user.id),
        )
        .await
        .unwrap();
    let cross_cycle = store
        .pm_views()
        .add_issue_to_cycle(proj_a.id, cycle.id, issue_b.id)
        .await;
    assert!(cross_cycle.is_err());
    store
        .pm_views()
        .add_issue_to_cycle(proj_a.id, cycle.id, issue_a.id)
        .await
        .unwrap();
    assert!(
        store
            .pm_views()
            .remove_issue_from_cycle(proj_a.id, cycle.id, issue_a.id)
            .await
            .unwrap()
    );
    assert!(
        store
            .pm_views()
            .delete_cycle(proj_a.id, cycle.id)
            .await
            .unwrap()
    );

    // 4. 验证 workspace_handoff_jobs 活跃租约唯一约束冲突返回 Conflict
    let sbx = store
        .sandboxes()
        .create_sandbox(flow_storage::NewSandboxParams {
            project_id: Some(proj_a.id),
            key: format!("sbx-{uniq}"),
            name: "测试沙箱".to_string(),
            mode: flow_protocol::SandboxMode::Persistent,
            driver: "docker".to_string(),
            image: None,
            workspace_path: Some(format!("/tmp/zf-{uniq}")),
            container_name: None,
            source_sandbox_id: None,
            bound_run_id: None,
            spec: flow_protocol::SandboxSpec::default(),
            created_by: Some(user.id),
        })
        .await
        .unwrap();
    let job1 = store
        .handoff_jobs()
        .create_handoff(
            Some(proj_a.id),
            "conversation",
            user.id,
            "run",
            None,
            Some(sbx.id),
            &json!({}),
            120,
            Some(user.id),
        )
        .await
        .unwrap();
    let job2 = store
        .handoff_jobs()
        .create_handoff(
            Some(proj_a.id),
            "conversation",
            user.id,
            "run",
            None,
            Some(sbx.id),
            &json!({}),
            120,
            Some(user.id),
        )
        .await;
    assert!(matches!(job2, Err(StorageError::Conflict(_))));
    store
        .handoff_jobs()
        .finish_handoff(proj_a.id, job1.id, &job1.lease_token, "completed")
        .await
        .unwrap();

    // 5. 验证通知派发去重表原子抢占
    let bot = store
        .notifications()
        .create_bot(
            Uuid::new_v4(),
            Some(proj_a.id),
            Some(user.id),
            "project",
            "webhook",
            "测试机器人",
            "sealed-url",
            None,
            1,
            json!([]),
            "",
            "auto",
        )
        .await
        .unwrap();
    let wf_ir = flow_protocol::WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("rm-wf-{uniq}"),
        name: "通知去重测试工作流".to_string(),
        description: String::new(),
        extends: None,
        metadata: Default::default(),
        requirements: vec![],
        defaults: Default::default(),
        sandbox: Default::default(),
        nodes: vec![],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf = store
        .workflows()
        .upsert_workflow(
            Some(proj_a.id),
            false,
            None,
            "schema_version = \"v1\"\n",
            &wf_ir,
            Some(user.id),
            true,
        )
        .await
        .unwrap();
    let run = store
        .runs()
        .create_run(
            Some(proj_a.id),
            wf.id,
            wf.current_revision,
            None,
            Some(user.id),
            serde_json::to_value(&wf_ir).unwrap(),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    let dedupe_key = format!("run-dedupe-{uniq}");
    let first = store
        .notifications()
        .try_claim_dispatch_dedupe(&dedupe_key, run.id, bot.id, "run.finished")
        .await
        .unwrap();
    let second = store
        .notifications()
        .try_claim_dispatch_dedupe(&dedupe_key, run.id, bot.id, "run.finished")
        .await
        .unwrap();
    assert!(first);
    assert!(!second);

    let _ = std::fs::remove_dir_all(&tmp);
}
