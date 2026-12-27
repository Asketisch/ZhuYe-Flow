#![deny(warnings)]
//! DAG 交互控制 HTTP API + Worker + PostgreSQL 全链路端到端测试（全离线）。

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
    for _ in 0..100 {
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
async fn interactive_pause_input_breakpoints_and_jump_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let workspace_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-interactive-e2e-key32b";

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
            jwt_secret: "interactive-e2e-jwt".to_string(),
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
        worker_id: format!("ie2e-w-{}", Uuid::new_v4().simple()),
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
    let owner_reg: Value = client
        .post(format!("{base}/api/v1/auth/register"))
        .json(&json!({
            "email": format!("iowner_{suffix}@zhuye.dev"),
            "display_name": "IOwner",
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
            "email": format!("iviewer_{suffix}@zhuye.dev"),
            "display_name": "IViewer",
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

    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "slug": format!("ie2e_{suffix}"),
            "name": "Interactive E2E"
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
        .json(&json!({ "user_id": viewer_id, "role": "viewer" }))
        .send()
        .await
        .unwrap();
    assert_eq!(add_mem.status(), 200);

    // 使用带结构化输入与多阶段 DAG 的 TOML
    let toml_src = format!(
        r#"
schema_version = "v1"
key = "ie2e-dag-{suffix}"
name = "Interactive Controls E2E"

[sandbox]
driver = "passthrough"

[[nodes]]
id = "plan"
title = "规划确认"
kind = "task"
executor = "transform"

[nodes.config.outputs]
planned = "true"

[nodes.interaction]
pause_before = true

[nodes.interaction.before_input]
prompt = "请输入本次构建模块名称"

[[nodes.interaction.before_input.fields]]
name = "target_mod"
label = "模块名"
type = "text"
required = true
promote_to_var = true

[[nodes]]
id = "build"
title = "模块构建"
kind = "task"
executor = "shell"

[nodes.config]
command = "echo build-{{{{ target_mod }}}}-{{{{ extra_flag | default('v1') }}}}"

[[nodes]]
id = "verify"
title = "最终验证"
kind = "agent"
harness = "mock"
model = "mock"
node_prompt = "[[mock:output=verified]]"
"#
    );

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

    let run_resp: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/runs"))
        .bearer_auth(&owner_token)
        .json(&json!({ "inputs": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_id = run_resp["id"].as_str().unwrap().to_string();

    // 1) 等待 plan 执行前挂起为 waiting_input
    let d1 = poll_run_status(&client, &base, &owner_token, &run_id, &["waiting_input"]).await;
    assert_eq!(d1["run"]["status"], "waiting_input");

    // Viewer 无权提交输入 / 设置断点 / 跳转
    let forbidden_input = client
        .post(format!("{base}/api/v1/runs/{run_id}/nodes/plan/input"))
        .bearer_auth(&viewer_token)
        .json(&json!({ "action": "submit", "values": { "target_mod": "hack" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_input.status(), 403);

    // 2) 检查前置跳转候选列表并验证禁止跳向下游节点
    let targets_res = client
        .get(format!(
            "{base}/api/v1/runs/{run_id}/nodes/verify/jump-targets"
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(targets_res.status(), 200);
    let targets_json: Value = targets_res.json().await.unwrap();
    let target_ids: Vec<&str> = targets_json["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["node_id"].as_str())
        .collect();
    assert_eq!(target_ids, vec!["verify", "build", "plan"]);

    let bad_jump = client
        .post(format!("{base}/api/v1/runs/{run_id}/jump"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "from_node_id": "plan",
            "target_node_id": "verify",
            "reason": "非法跳向下游"
        }))
        .send()
        .await
        .unwrap();
    assert!(bad_jump.status().is_client_error());

    // 3) 缺少必填字段时应被校验拦截 (400/422)
    let invalid_input = client
        .post(format!("{base}/api/v1/runs/{run_id}/nodes/plan/input"))
        .bearer_auth(&owner_token)
        .json(&json!({ "action": "submit", "values": {} }))
        .send()
        .await
        .unwrap();
    assert!(invalid_input.status().is_client_error());

    // 4) 先挂载运行时断点：在 verify 前暂停，再提交 plan 必填输入
    let bp_res = client
        .put(format!("{base}/api/v1/runs/{run_id}/breakpoints"))
        .bearer_auth(&owner_token)
        .json(&json!({ "before": ["verify"], "after": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(bp_res.status(), 200);

    let plan_lock = d1["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["node_id"] == "plan" && a["status"] == "pending")
        .unwrap()["lock_version"]
        .as_i64()
        .unwrap();

    let missing_lock = client
        .post(format!("{base}/api/v1/runs/{run_id}/nodes/plan/input"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "action": "submit",
            "values": { "target_mod": "billing" },
            "feedback": "缺少锁版本"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_lock.status(), 400);

    let submit_res = client
        .post(format!("{base}/api/v1/runs/{run_id}/nodes/plan/input"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "action": "submit",
            "values": { "target_mod": "billing" },
            "feedback": "按计费模块构建",
            "lock_version": plan_lock
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(submit_res.status(), 200);

    // Worker 完成 plan 与 build 后命中 verify 运行时前断点暂停
    let d2 = poll_run_status(&client, &base, &owner_token, &run_id, &["paused"]).await;
    assert!(
        d2["node_runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["node_id"] == "build" && n["status"] == "succeeded")
    );

    // 5) 摘除断点并从 verify 手动跳转回前置节点 build（携带 variables_patch），最终收敛成功
    let clear_bp = client
        .put(format!("{base}/api/v1/runs/{run_id}/breakpoints"))
        .bearer_auth(&owner_token)
        .json(&json!({ "before": [], "after": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_bp.status(), 200);

    let jump_res = client
        .post(format!("{base}/api/v1/runs/{run_id}/jump"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "from_node_id": "verify",
            "target_node_id": "build",
            "reason": "使用 extra_flag=v2 重建",
            "variables_patch": { "extra_flag": "v2" },
            "workspace_policy": "keep"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(jump_res.status(), 200);

    let d_final = poll_run_status(&client, &base, &owner_token, &run_id, &["succeeded"]).await;
    let stdout = d_final["run"]["variables"]["nodes"]["build"]["stdout"]
        .as_str()
        .unwrap_or("");
    assert!(stdout.contains("build-billing-v2"), "实际输出: {stdout}");

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(3), worker_handle).await;
    api_handle.abort();
}
