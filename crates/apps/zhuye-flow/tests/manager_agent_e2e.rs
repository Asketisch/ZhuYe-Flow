#![deny(warnings)]
//! 工作流级管理 Agent HTTP API + Worker + PostgreSQL 全链路端到端测试（全离线）。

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

async fn poll_run_terminal(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    run_id: &str,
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
        let st = detail["run"]["status"].as_str().unwrap_or("");
        if matches!(st, "succeeded" | "failed" | "cancelled") {
            return detail;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等待 Run {run_id} 达到终态超时");
}

#[tokio::test]
async fn manager_agent_overview_and_report_cache_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let workspace_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-manager-e2e-key-32b!!";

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
            jwt_secret: "manager-e2e-jwt".to_string(),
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
        worker_id: format!("me2e-w-{}", Uuid::new_v4().simple()),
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
            "email": format!("mowner_{suffix}@zhuye.dev"),
            "display_name": "MOwner",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner_reg["access_token"].as_str().unwrap().to_string();

    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&owner_token)
        .json(&json!({
            "slug": format!("me2e_{suffix}"),
            "name": "Manager E2E"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let proj_id = proj["id"].as_str().unwrap().to_string();

    let toml_src = format!(
        r#"
schema_version = "v1"
key = "me2e-dag-{suffix}"
name = "Manager Agent E2E"

[manager]
enabled = true
harness = "mock"
model = "mock"
max_interventions = 2
prompt = '[[mock:manager_round_1={{"action":"retry_node","target_node_id":"flaky","guidance":"fixed","reason":"retry once"}}]] [[mock:manager_complete={{"action":"complete","reason":"all ok","summary":"done summary","next_steps":["deploy"]}}]]'

[[nodes]]
id = "prep"
title = "准备步骤"
kind = "task"
executor = "shell"
[nodes.config]
command = "echo prep-ok"

[[nodes]]
id = "flaky"
title = "波动节点"
kind = "agent"
harness = "mock"
model = "mock"
node_prompt = "{{% if guidance is defined and guidance %}}[[mock:output=healed]]{{% else %}}[[mock:fail]]{{% endif %}}"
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
    let wf_id = wf["id"].as_str().expect("workflow id").to_string();

    let run: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/runs"))
        .bearer_auth(&owner_token)
        .json(&json!({ "inputs": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_id = run["id"].as_str().expect("run id").to_string();

    let detail = poll_run_terminal(&client, &base, &owner_token, &run_id).await;
    assert_eq!(detail["run"]["status"], "succeeded");

    let overview: Value = client
        .get(format!("{base}/api/v1/runs/{run_id}/manager"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(overview["has_cache_file"], true);
    assert_eq!(overview["summary"]["total_interventions"], 2);
    assert_eq!(overview["summary"]["failure_interventions"], 1);
    assert_eq!(overview["summary"]["final_summary"], "done summary");
    assert_eq!(
        overview["interventions"][0]["decision_action"],
        "retry_node"
    );
    assert_eq!(overview["interventions"][1]["decision_action"], "complete");

    let jsonl_resp = client
        .get(format!("{base}/api/v1/runs/{run_id}/manager/report-cache"))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(jsonl_resp.status(), 200);
    let body = jsonl_resp.text().await.unwrap();
    let count = body.lines().filter(|l| !l.trim().is_empty()).count();
    assert_eq!(count, 3); // prep(ok), flaky#1(failed), flaky#2(ok)

    shutdown.cancel();
    let _ = worker_handle.await;
    api_handle.abort();
}
