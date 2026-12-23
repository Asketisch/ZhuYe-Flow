#![deny(warnings)]
//! 控制面 API + SSE + 无状态 Worker + PostgreSQL 全链路端到端测试（完全离线）。

use std::time::Duration;

use flow_api::{ApiConfig, AppState, build_router};
use flow_domain::CredentialVault;
use flow_storage::{PgStorage, StorageConfig};
use flow_worker::{WorkerConfig, run_worker_with_shutdown};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn pg_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".to_string()
    })
}

async fn poll_run_status(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    run_id: &str,
    expected: &[&str],
) -> Value {
    for _ in 0..80 {
        let resp = client
            .get(format!("{base}/api/v1/runs/{run_id}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let detail: Value = resp.json().await.unwrap();
        let status = detail["run"]["status"].as_str().unwrap_or("");
        if expected.contains(&status) {
            return detail;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等待 Run {run_id} 进入状态 {expected:?} 超时");
}

#[tokio::test]
async fn http_sse_worker_approval_rework_rbac_and_artifacts_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let workspace_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-e2e-test-master-key-32b";

    let storage = PgStorage::connect(&StorageConfig {
        database_url: db_url.clone(),
        artifact_root_dir: artifacts_dir.path().to_path_buf(),
    })
    .await
    .expect("需先运行 `make dev-db` 启动 PG 17");
    storage.migrate().await.unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let api_state = AppState {
        storage: storage.clone(),
        vault: CredentialVault::from_passphrase_or_hex(master_key, 1).unwrap(),
        config: ApiConfig {
            listen_addr: addr,
            database_url: db_url.clone(),
            artifact_root_dir: artifacts_dir.path().to_path_buf(),
            static_dir: None,
            jwt_secret: "e2e-jwt-secret".to_string(),
            master_key: master_key.to_string(),
        },
    };
    let app = build_router(api_state);
    let api_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let shutdown = CancellationToken::new();
    let worker_tok = shutdown.clone();
    let worker_cfg = WorkerConfig {
        worker_id: format!("e2e-worker-{}", Uuid::new_v4().simple()),
        database_url: db_url,
        artifact_root_dir: artifacts_dir.path().to_path_buf(),
        workspace_base: workspace_dir.path().to_path_buf(),
        master_key: master_key.to_string(),
        max_concurrent_runs: 2,
        lease_secs: 20,
    };
    let worker_handle = tokio::spawn(async move {
        let _ = run_worker_with_shutdown(worker_cfg, worker_tok).await;
    });

    let client = reqwest::Client::new();
    let suffix = Uuid::new_v4().simple().to_string();

    unsafe {
        std::env::set_var("ZHUYE_FLOW_ALLOW_SIGNUP", "true");
    }
    // 1. 注册两个用户（确保第一个可能是 admin 或普通用户，第二个必为普通用户以验证 RBAC）
    let owner_reg: Value = client
        .post(format!("{base}/api/v1/auth/register"))
        .json(&json!({
            "email": format!("owner_{suffix}@zhuye.dev"),
            "display_name": "Owner",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner_reg["access_token"].as_str().unwrap().to_string();

    let viewer_reg: Value = client
        .post(format!("{base}/api/v1/auth/register"))
        .json(&json!({
            "email": format!("viewer_{suffix}@zhuye.dev"),
            "display_name": "Viewer",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let viewer_token = viewer_reg["access_token"].as_str().unwrap().to_string();
    let viewer_id = viewer_reg["user"]["id"].as_str().unwrap().to_string();

    // 2. 创建项目并授予 Viewer 只读权限
    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "slug": format!("e2e_{suffix}"),
            "name": "E2E Project"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let proj_id = proj["id"].as_str().unwrap().to_string();

    let add_mem = client
        .put(format!("{base}/api/v1/projects/{proj_id}/members"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "user_id": viewer_id,
            "role": "viewer"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(add_mem.status(), 200);

    // 3. 写入项目级密钥并校验返参永不泄漏明文
    let cred: Value = client
        .post(format!("{base}/api/v1/credentials"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "scope": "project_shared",
            "project_id": proj_id,
            "name": "TEST_API_KEY",
            "secret_value": "sk-super-secret-value-9999"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!cred.to_string().contains("sk-super-secret-value-9999"));
    assert!(cred["masked_preview"].as_str().unwrap().contains("****"));

    // 4. 创建工作流（包含产物写入 + Approval + reject_to + finally）
    let toml_src = format!(
        r#"
schema_version = "v1"
key = "e2e-flow-{suffix}"
name = "E2E Approval Rework"

[sandbox]
driver = "passthrough"

[[nodes]]
id = "build"
title = "生成交付物"
kind = "agent"
harness = "mock"
model = "mock"
node_prompt = "[[mock:write:dist/report.md:hello-artifact]] [[mock:output=built]]"

[[nodes.artifact_outputs]]
name = "report"
path = "dist/report.md"
media_type = "text/markdown"
required = true

[[nodes]]
id = "gate"
title = "发布审批"
kind = "approval"
prompt = "请审核产物 dist/report.md"
reject_to = "build"

[nodes.policy]
max_reworks = 2

[[finally_nodes]]
id = "wrap"
title = "收尾记录"
kind = "task"
executor = "transform"

[finally_nodes.config.outputs]
done = "true"
"#
    );

    // Viewer 越权创建工作流应被 403 拦截
    let forbidden_wf = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&viewer_token)
        .json(&json!({
            "project_id": proj_id,
            "source_toml": toml_src,
            "publish": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_wf.status(), 403);

    let wf: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "project_id": proj_id,
            "source_toml": toml_src,
            "publish": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_id = wf["id"].as_str().unwrap().to_string();

    // 5. 触发 Run，等待 Worker 执行至 WaitingApproval
    let run_resp: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/runs"))
        .bearer_auth(&owner_token)
        .json(&json!({ "inputs": { "env": "staging" } }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_id = run_resp["id"].as_str().unwrap().to_string();

    let detail1 =
        poll_run_status(&client, &base, &owner_token, &run_id, &["waiting_approval"]).await;
    let app1 = detail1["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["status"] == "pending")
        .unwrap();
    let app1_id = app1["id"].as_str().unwrap().to_string();
    let lock1 = app1["lock_version"].as_i64().unwrap();

    // 错误 lock_version 应返回 409 乐观锁冲突
    let stale_decide = client
        .post(format!("{base}/api/v1/approvals/{app1_id}/decide"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "decision": "approve",
            "lock_version": lock1 + 99
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stale_decide.status(), 409);

    // 6. 提交 Reject 打回返工，并验证旧产物标 stale
    let reject_res = client
        .post(format!("{base}/api/v1/approvals/{app1_id}/decide"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "decision": "reject",
            "feedback": "需要补充章节",
            "lock_version": lock1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reject_res.status(), 200);

    // 等待第 2 次挂起到审批节点
    let mut app2_opt = None;
    for _ in 0..80 {
        let d = poll_run_status(&client, &base, &owner_token, &run_id, &["waiting_approval"]).await;
        if let Some(a) = d["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["status"] == "pending")
        {
            app2_opt = Some(a.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    let app2 = app2_opt.expect("应生成第 2 个待审批记录");
    let app2_id = app2["id"].as_str().unwrap().to_string();
    let lock2 = app2["lock_version"].as_i64().unwrap();

    // 7. 审批通过，等待 Run 完成为 succeeded
    let approve_res = client
        .post(format!("{base}/api/v1/approvals/{app2_id}/decide"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "decision": "approve",
            "feedback": "验收通过",
            "lock_version": lock2
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(approve_res.status(), 200);

    let final_detail = poll_run_status(&client, &base, &owner_token, &run_id, &["succeeded"]).await;
    assert_eq!(final_detail["sandbox"]["mode"], "ephemeral");
    assert_eq!(final_detail["sandbox"]["status"], "destroyed");
    let artifacts = final_detail["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 2);
    assert_eq!(
        artifacts.iter().filter(|a| a["is_stale"] == true).count(),
        1
    );
    let latest_art_id = artifacts.iter().find(|a| a["is_stale"] == false).unwrap()["id"]
        .as_str()
        .unwrap();

    // 8. 下载产物内容 + SSE 流式拉取事件
    let art_text = client
        .get(format!("{base}/api/v1/artifacts/{latest_art_id}/download"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(art_text, "hello-artifact");

    let sse_resp = client
        .get(format!("{base}/api/v1/runs/{run_id}/events"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let sse_body = sse_resp.text().await.unwrap();
    assert!(sse_body.contains("run.finished"));
    assert!(sse_body.contains("approval.decided"));
    assert!(sse_body.contains("sandbox.destroyed"));

    // 9. 常驻沙盒 API 创建、Worker 异步建置就绪与销毁闭环
    let created_sbx: Value = client
        .post(format!("{base}/api/v1/sandboxes"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "project_id": proj_id,
            "key": format!("persist_{suffix}"),
            "name": "E2E 常驻沙盒",
            "driver": "passthrough",
            "init_commands": ["echo persistent-ok > .ready"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sbx_id = created_sbx["id"].as_str().unwrap().to_string();

    let mut became_ready = false;
    for _ in 0..40 {
        let sbx_res: Value = client
            .get(format!("{base}/api/v1/sandboxes/{sbx_id}"))
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if sbx_res["status"] == "ready" {
            became_ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(became_ready, "常驻沙盒应由 Worker 自动建置为 ready");

    let del_res = client
        .delete(format!("{base}/api/v1/sandboxes/{sbx_id}"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(del_res.status(), 200);

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(3), worker_handle).await;
    api_handle.abort();
}
