#![deny(warnings)]
//! 控制面 API + Worker + PostgreSQL + MCP Gateway 全功能端到端测试（完全离线）。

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

async fn poll_run(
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
        let st = detail["run"]["status"].as_str().unwrap_or("");
        if expected.contains(&st) {
            return detail;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("等待 Run {run_id} 进入 {expected:?} 超时");
}

#[tokio::test]
async fn foundational_api_rules_repos_issues_run_control_workspace_and_mcp_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let workspace_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-e2e-test-master-key-32b";

    let storage = PgStorage::connect(&StorageConfig {
        database_url: db_url.clone(),
        artifact_root_dir: artifacts_dir.path().to_path_buf(),
    })
    .await
    .expect("需要可用的 PostgreSQL 17");
    storage.migrate().await.unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let app = build_router(AppState {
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
    });
    let api_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let shutdown = CancellationToken::new();
    let worker_tok = shutdown.clone();
    let worker_handle = tokio::spawn(async move {
        let _ = run_worker_with_shutdown(
            WorkerConfig {
                worker_id: format!("e2e-fc-{}", Uuid::new_v4().simple()),
                database_url: db_url,
                artifact_root_dir: artifacts_dir.path().to_path_buf(),
                workspace_base: workspace_dir.path().to_path_buf(),
                master_key: master_key.to_string(),
                max_concurrent_runs: 2,
                lease_secs: 20,
            },
            worker_tok,
        )
        .await;
    });

    let client = reqwest::Client::new();
    let suffix = Uuid::new_v4().simple().to_string();

    // 1. 创建平台管理员并登录（Stdio MCP 注册受管理员红线保护，需显式 platform_admin，避免依赖空库首个注册用户）。
    let email = format!("e2e_{suffix}@zhuye.dev");
    let pw_hash = flow_api::auth::hash_password_for_cli("password123").unwrap();
    storage
        .users()
        .create_user(&email, "E2E", &pw_hash, "platform_admin")
        .await
        .unwrap();
    let reg: Value = client
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({ "email": email, "password": "password123" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tok = reg["access_token"].as_str().unwrap().to_string();
    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&tok)
        .json(&json!({
            "slug": format!("proj_{suffix}"),
            "name": "Foundational E2E"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["id"].as_str().unwrap();

    // 2. Rules + MCP 批量 JSON 导入 + 仓库注册
    let rule_resp = client
        .post(format!("{base}/api/v1/rules"))
        .bearer_auth(&tok)
        .json(&json!({
            "project_id": pid,
            "spec": { "key": format!("rule_{suffix}"), "name": "R", "content": "always test", "priority": 120 }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rule_resp.status(), 200);

    let mcp_imp = client
        .post(format!("{base}/api/v1/mcp-servers/import"))
        .bearer_auth(&tok)
        .json(&json!({
            "project_id": pid,
            "mcpServers": {
                format!("echo_{suffix}"): { "command": "cat", "args": [] }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_imp.status(), 200);

    let repo_resp = client
        .post(format!("{base}/api/v1/projects/{pid}/repositories"))
        .bearer_auth(&tok)
        .json(&json!({
            "repo_url": "https://github.com/zhuye-family/demo.git",
            "default_branch": "main",
            "work_branch_prefix": "flow/"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(repo_resp.status(), 200);

    // 3. 创建并发布工作流（含 shell 写入文件 + 失败节点 + 人工审批 + 产物输出）
    let wf_toml = format!(
        r#"
schema_version = "v1"
key = "wf_e2e_{suffix}"
name = "E2E 基础能力流"

[[nodes]]
id = "prep"
title = "生成文件"
kind = "task"
executor = "shell"
[nodes.config]
command = "printf '# Hello Artifact' > hello.md"
[[nodes.artifact_outputs]]
name = "hello_doc"
path = "hello.md"
media_type = "text/markdown"
required = true

[[nodes]]
id = "fail_step"
title = "可放行检查"
kind = "task"
executor = "shell"
[nodes.config]
command = "exit 1"

[[nodes]]
id = "human_gate"
title = "最终批准"
kind = "approval"
prompt = "是否通过"
"#
    );
    let wf: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&tok)
        .json(&json!({ "project_id": pid, "source_toml": wf_toml }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_id = wf["id"].as_str().unwrap();

    let pub_r = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/publish"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(pub_r.status(), 200);

    // Deploy as API：绑定命名运行端点后，可按名触发已发布工作流。
    let endpoint_name = format!("e2e-run-{suffix}");
    let bind: Value = client
        .put(format!("{base}/api/v1/workflows/{wf_id}/endpoint"))
        .bearer_auth(&tok)
        .json(&json!({ "endpoint_name": endpoint_name }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        bind["run_url"],
        json!(format!("/api/v1/run/{endpoint_name}")),
        "端点绑定应回显运行地址"
    );

    let named_run: Value = client
        .post(format!("{base}/api/v1/run/{endpoint_name}"))
        .bearer_auth(&tok)
        .json(&json!({ "inputs": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        named_run["workflow_id"],
        json!(wf_id),
        "命名端点应路由到绑定的工作流"
    );

    // 并发编辑冲突检测：提供过期基线保存应返回 409。
    let stale_save = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&tok)
        .json(&json!({
            "project_id": pid,
            "source_toml": wf_toml,
            "expected_updated_at": "2020-01-01T00:00:00Z"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stale_save.status(), 409, "过期基线保存应返回并发冲突");

    let preflight: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/preflight"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(preflight["ready"], json!(true));

    // 4. 创建需求并一键派发 Run
    let issue: Value = client
        .post(format!("{base}/api/v1/projects/{pid}/issues"))
        .bearer_auth(&tok)
        .json(&json!({ "title": "实现基础功能", "workflow_id": wf_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let issue_id = issue["id"].as_str().unwrap();

    let disp: Value = client
        .post(format!("{base}/api/v1/issues/{issue_id}/dispatch"))
        .bearer_auth(&tok)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_id = disp["run"]["id"].as_str().unwrap().to_string();

    // 5. 等待 fail_step 失败 -> 手动放行 pass -> 等待审批 -> 直接 approve_run -> succeeded
    poll_run(&client, &base, &tok, &run_id, &["failed"]).await;
    let pass_r = client
        .post(format!("{base}/api/v1/runs/{run_id}/pass"))
        .bearer_auth(&tok)
        .json(&json!({ "node_id": "fail_step", "reason": "ok" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pass_r.status(), 200);

    let waiting = poll_run(&client, &base, &tok, &run_id, &["waiting_approval"]).await;
    let art_id = waiting["artifacts"][0]["id"].as_str().unwrap();

    // 工作区文件树 + 读取 + 沙箱命令 + 产物内联预览 + logs.txt
    let tree: Value = client
        .get(format!("{base}/api/v1/runs/{run_id}/workspace/tree"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        tree["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "hello.md")
    );

    let prev = client
        .get(format!("{base}/api/v1/artifacts/{art_id}/preview"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(prev.status(), 200);
    assert!(prev.text().await.unwrap().contains("Hello Artifact"));

    let appr = client
        .post(format!("{base}/api/v1/runs/{run_id}/approve"))
        .bearer_auth(&tok)
        .json(&json!({ "feedback": "ship it" }))
        .send()
        .await
        .unwrap();
    assert_eq!(appr.status(), 200);

    poll_run(&client, &base, &tok, &run_id, &["succeeded"]).await;
    let logs = client
        .get(format!("{base}/api/v1/runs/{run_id}/logs.txt"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(logs.contains("prep"));

    // 验证 Issue 状态已随 Run 终态异步收敛为 in_review（避免引擎先落库 succeeded 造成的短暂窗口）
    let mut final_issue_status = String::new();
    for _ in 0..60 {
        let issue_after: Value = client
            .get(format!("{base}/api/v1/issues/{issue_id}"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        final_issue_status = issue_after["issue"]["status"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if final_issue_status == "in_review" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(final_issue_status, "in_review");

    // 6. 测试控制面 /mcp Gateway 与 Analytics
    let mcp_init: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&tok)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        mcp_init["result"]["serverInfo"]["name"],
        json!("zhuye-flow-platform")
    );

    let mcp_tools: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&tok)
        .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(mcp_tools["result"]["tools"].as_array().unwrap().len() >= 10);

    let analytics: Value = client
        .get(format!("{base}/api/v1/analytics?project_id={pid}"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(analytics["total_runs"].as_i64().unwrap_or(0) >= 1);

    // 模型费率卡：共享 dev 库上注册用户可能非平台管理员，写入按角色放行或 403，
    // 但费率列表与成本报告（读路径）对已认证用户必须始终可用。
    let pricing_resp = client
        .post(format!("{base}/api/v1/pricing"))
        .bearer_auth(&tok)
        .json(&json!({
            "provider": "zhuye",
            "model": "mock-model",
            "input_per_m_usd": 1.0,
            "output_per_m_usd": 2.0
        }))
        .send()
        .await
        .unwrap();
    assert!(
        pricing_resp.status().is_success() || pricing_resp.status() == 403,
        "费率写入应成功或因非管理员被拒，实际 {}",
        pricing_resp.status()
    );
    if pricing_resp.status().is_success() {
        let pricing: Value = pricing_resp.json().await.unwrap();
        assert_eq!(pricing["provider"], "zhuye", "费率写入应回显条目");
    }

    let pricing_list: Value = client
        .get(format!("{base}/api/v1/pricing"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(pricing_list["items"].is_array(), "费率列表应返回条目");

    let cost_report: Value = client
        .get(format!(
            "{base}/api/v1/analytics/cost-report?project_id={pid}"
        ))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cost_report["report"]["rows"].is_array(), "成本报告应返回行");

    // WebSocket 事件通道路由已注册：无升级头的普通 GET 不应 404。
    let ws_probe = client
        .get(format!(
            "{base}/api/v1/runs/00000000-0000-0000-0000-000000000000/events/ws?token="
        ))
        .send()
        .await
        .unwrap();
    assert_ne!(ws_probe.status(), 404, "WS 事件通道路由应已注册");

    shutdown.cancel();
    let _ = worker_handle.await;
    api_handle.abort();
}
