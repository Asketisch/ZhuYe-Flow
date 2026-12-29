//! `flow-storage` PostgreSQL 集成测试：验证迁移、Lease 认领、generation 围栏、
//! 乐观锁审批及 `LISTEN/NOTIFY` 事件总线。

use std::collections::BTreeMap;

use flow_protocol::{
    FlowEvent, FlowEventCategory, NodeExecutionPolicy, NodeKind, NodeSpec, RunStatus, WorkflowIr,
    WorkflowMetadata,
};
use flow_storage::{EventBus, PgStorage, StorageConfig};
use uuid::Uuid;

fn test_db_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".into())
}

#[tokio::test]
async fn pg_migrations_lease_and_event_bus_end_to_end() {
    let tmp = std::env::temp_dir().join(format!("zf-blob-{}", Uuid::new_v4()));
    let cfg = StorageConfig {
        database_url: test_db_url(),
        artifact_root_dir: tmp.clone(),
    };
    let Ok(store) = PgStorage::connect(&cfg).await else {
        eprintln!("跳过 PG 集成测试：无法连接 {}", cfg.database_url);
        return;
    };
    store.migrate().await.expect("数据库迁移应成功");

    // 1. 创建用户、项目与工作流
    let uniq = Uuid::new_v4().simple().to_string();
    let user = store
        .users()
        .create_user(&format!("u-{uniq}@example.com"), "测试用户", "hash", "user")
        .await
        .expect("创建用户");
    let proj = store
        .projects()
        .create_project(&format!("proj-{uniq}"), "测试项目", "", user.id)
        .await
        .expect("创建项目");

    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf-{uniq}"),
        name: "测试流程".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: Default::default(),
        nodes: vec![NodeSpec {
            id: "step_1".to_string(),
            title: "步骤 1".to_string(),
            kind: NodeKind::Task {
                executor: "shell".to_string(),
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
        }],
        edges: vec![],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };

    let wf = store
        .workflows()
        .upsert_workflow(
            Some(proj.id),
            false,
            None,
            "key = \"demo\"",
            &ir,
            Some(user.id),
            true,
        )
        .await
        .expect("保存并发布工作流");

    // 2. 创建 Run 并验证互斥 Lease 认领与 generation 围栏
    let run = store
        .runs()
        .create_run(
            Some(proj.id),
            wf.id,
            1,
            None,
            Some(user.id),
            serde_json::to_value(&ir).unwrap(),
            serde_json::json!({}),
            serde_json::json!({}),
        )
        .await
        .expect("创建 Run");

    // 使用精确认领避免共享 CI 数据库中遗留 queued Run 干扰本用例的租约互斥断言
    let claimed_a = store
        .runs()
        .claim_specific_run(run.id, "worker-a", 30)
        .await
        .expect("认领不应出错")
        .expect("应认领到刚创建的 Run");
    assert_eq!(claimed_a.id, run.id);
    assert_eq!(claimed_a.execution_generation, 1);

    // 第二个 Worker 尝试认领同一 Run 应返回 None
    let claimed_b = store
        .runs()
        .claim_specific_run(run.id, "worker-b", 30)
        .await
        .unwrap();
    assert!(claimed_b.is_none(), "同一 Run 不得被两个 Worker 同时持有");

    // 正确 generation 续期成功，错误 generation 拒绝
    assert!(
        store
            .runs()
            .renew_lease(run.id, "worker-a", 1, 30)
            .await
            .unwrap()
    );
    assert!(
        !store
            .runs()
            .renew_lease(run.id, "worker-a", 99, 30)
            .await
            .unwrap()
    );

    // 3. 验证实时事件落库与 LISTEN/NOTIFY 订阅
    let bus = store.event_bus();
    let mut rx = bus
        .spawn_run_listener(run.id)
        .await
        .expect("启动 NOTIFY 监听");
    bus.publish(&FlowEvent::new(
        run.id,
        Some("step_1".to_string()),
        FlowEventCategory::Lifecycle,
        "node.started",
        serde_json::json!({"ok": true}),
    ))
    .await
    .expect("发布事件");
    let seq = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("应在 3 秒内收到 NOTIFY")
        .expect("频道不应关闭");
    assert!(seq > 0);

    // 4. 验证审批乐观锁防并发覆盖
    let appr = store
        .approvals()
        .create_pending(
            run.id,
            Some(proj.id),
            "step_1",
            "请确认",
            serde_json::json!({}),
            None,
        )
        .await
        .expect("创建审批");
    let approved = store
        .approvals()
        .decide_with_lock(
            appr.id,
            appr.lock_version,
            "approved",
            "approve",
            Some("LGTM"),
            None,
            user.id,
        )
        .await
        .expect("首次审批应成功");
    assert_eq!(approved.lock_version, 2);
    let conflict = store
        .approvals()
        .decide_with_lock(
            appr.id,
            appr.lock_version,
            "rejected",
            "reject",
            None,
            None,
            user.id,
        )
        .await;
    assert!(conflict.is_err(), "重复或过期版本审批必须被乐观锁拒绝");

    // 清理测试 Run 状态使其不再阻塞后续队列
    store
        .runs()
        .finish_or_suspend_lease(
            run.id,
            "worker-a",
            1,
            RunStatus::Succeeded,
            &serde_json::json!({}),
            &serde_json::json!({}),
            None,
        )
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(tmp);
}
