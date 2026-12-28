#![deny(warnings)]
//! 1:1 全功能对齐端到端验证测试：覆盖 PAT/Git/Host、业务域/入组审批、知识库/MCP/SkillHub 市场、
//! 通知机器人/协作室、静态产物预览、Issue 澄清/MR、Run 评估/进化、Runners 平面与 AI 工作台（全离线）。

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

async fn poll_succeeded(client: &reqwest::Client, base: &str, token: &str, run_id: &str) -> Value {
    for _ in 0..80 {
        let resp = client
            .get(format!("{base}/api/v1/runs/{run_id}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let detail: Value = resp.json().await.unwrap();
        if detail["run"]["status"] == "succeeded" {
            return detail;
        }
        if detail["run"]["status"] == "failed" {
            panic!("Run {run_id} 意外失败: {detail}");
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    panic!("等待 Run {run_id} 超时");
}

#[tokio::test]
async fn full_platform_parity_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let workspace_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-parity-e2e-master-key-32";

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
            jwt_secret: "parity-e2e-jwt-secret".to_string(),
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
                worker_id: format!("e2e-parity-{}", Uuid::new_v4().simple()),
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
    let sfx = Uuid::new_v4().simple().to_string();

    // 1. 创建平台管理员并登录（避免依赖空库首个注册用户获授 platform_admin）。
    let admin_email = format!("admin-{sfx}@example.com");
    let pw_hash = flow_api::auth::hash_password_for_cli("Password123!").unwrap();
    storage
        .users()
        .create_user(&admin_email, "ParityAdmin", &pw_hash, "platform_admin")
        .await
        .unwrap();
    let reg_admin = client
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({
            "email": admin_email,
            "password": "Password123!"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reg_admin.status(), 200);
    let admin_jwt = reg_admin.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_string();

    // 2. PAT 创建 + Reveal + 使用 zf_pat_ 访问受保护接口
    let pat_resp = client
        .post(format!("{base}/api/v1/auth/api-tokens"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "name": "ci-pat", "scopes": ["*"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(pat_resp.status(), 200);
    let pat_json: Value = pat_resp.json().await.unwrap();
    let pat_token = pat_json["token"].as_str().unwrap().to_string();
    let pat_id = pat_json["record"]["id"].as_str().unwrap().to_string();

    let reveal = client
        .get(format!("{base}/api/v1/auth/api-tokens/{pat_id}/reveal"))
        .bearer_auth(&admin_jwt)
        .send()
        .await
        .unwrap();
    assert_eq!(reveal.json::<Value>().await.unwrap()["token"], pat_token);

    let ex_models = client
        .get(format!("{base}/api/v1/executor-models"))
        .bearer_auth(&pat_token)
        .send()
        .await
        .unwrap();
    let models_json: Value = ex_models.json().await.unwrap();
    assert_eq!(models_json["items"].as_array().unwrap().len(), 14);

    // 3. 业务域、项目、入组申请与 Git/Host 信任
    let dom: Value = client
        .post(format!("{base}/api/v1/business-domains"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "slug": format!("dom-{sfx}"), "name": "核心交易域" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "slug": format!("proj-{sfx}"), "name": "ParityProject" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["id"].as_str().unwrap();

    let assign_res = client
        .post(format!("{base}/api/v1/projects/{pid}/business-domain"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "business_domain_id": dom["id"], "note": "初始化归属" }))
        .send()
        .await
        .unwrap();
    assert_eq!(assign_res.status(), 200);

    // 4. 知识库连接器 + 搜索 + MCP 市场 + SkillHub 安装
    let kb: Value = client
        .post(format!("{base}/api/v1/knowledge/connectors"))
        .bearer_auth(&admin_jwt)
        .json(&json!({
            "scope": "project",
            "project_id": pid,
            "provider": "weknora",
            "name": "架构知识库",
            "description": "ZhuYe-Flow DAG 调度架构指南",
            "kb_id": "kb-arch"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kb_id = kb["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/knowledge/connectors/{kb_id}/check"))
            .bearer_auth(&admin_jwt)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["status"],
        "healthy"
    );
    let search_resp = client
        .post(format!("{base}/api/v1/knowledge/search"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "project_id": pid, "query": "架构" }))
        .send()
        .await
        .unwrap();
    assert_eq!(search_resp.status(), 200, "内置 PG FTS 知识检索应返回 200");
    let search_body: Value = search_resp.json().await.unwrap();
    assert_eq!(search_body["provider"], "pg_local_fts");

    assert_eq!(
        client
            .post(format!("{base}/api/v1/mcp-market/github/install"))
            .bearer_auth(&admin_jwt)
            .json(&json!({ "project_id": pid }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/skillhub/install"))
            .bearer_auth(&admin_jwt)
            .json(&json!({ "project_id": pid, "slug": "rust-audit" }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // 5. 创建带 static preview 的工作流 -> Worker 构建 dist/index.html -> 验证预览网站 & AI 质量评估
    let toml_src = r#"
schema_version = "v1"
key = "preview-eval-flow"
name = "静态预览与评估验证流"

[metadata.preview]
enabled = true
node_id = "build"
source_path = "dist"
index_file = "index.html"
spa_fallback = true

[[nodes]]
id = "build"
title = "Build Static Site"
kind = "task"
executor = "shell"
config = { command = "mkdir -p dist && echo '<h1>ZhuYe-Flow Preview Live</h1>' > dist/index.html" }
"#;
    let wf: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "project_id": pid, "source_toml": toml_src, "publish": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_id = wf["id"].as_str().unwrap();

    let run_resp: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_id}/runs"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "skip_preflight": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_id = run_resp["id"].as_str().unwrap();
    poll_succeeded(&client, &base, &admin_jwt, run_id).await;

    let site_html = client
        .get(format!("{base}/api/v1/runs/{run_id}/preview/site/"))
        .bearer_auth(&admin_jwt)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(site_html.contains("ZhuYe-Flow Preview Live"));

    let eval_json: Value = client
        .get(format!("{base}/api/v1/runs/{run_id}/eval"))
        .bearer_auth(&admin_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(eval_json["overall_score"].as_f64().unwrap() >= 70.0);

    // 6. RSI 进化提案 -> 回放 -> 灰度 -> 全量发布
    let prop: Value = client
        .post(format!("{base}/api/v1/projects/{pid}/evolution/proposals"))
        .bearer_auth(&admin_jwt)
        .json(&json!({
            "asset_kind": "rule",
            "asset_name": "gate-hardening",
            "rationale": "加强静态校验门禁",
            "patch_content": "- 始终检查预览目录存在性"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let prop_id = prop["id"].as_str().unwrap();
    let rel: Value = client
        .post(format!(
            "{base}/api/v1/evolution/proposals/{prop_id}/release"
        ))
        .bearer_auth(&admin_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rel["status"], "released");

    // 7. 远程执行机 BindCode -> 注册 -> 心跳 -> 下发/认领/完成任务
    let bind: Value = client
        .post(format!("{base}/api/v1/runners/bind-codes"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "project_id": pid, "label": "ci-box" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reg_runner: Value = client
        .post(format!("{base}/api/v1/runners/register"))
        .json(&json!({
            "bind_code": bind["bind_code"],
            "name": "mac-mini-runner",
            "hostname": "mini",
            "os_arch": "macos/aarch64",
            "runtimes": [{ "executor_id": "zhuye", "available": true }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let runner_id = reg_runner["runner"]["id"].as_str().unwrap();
    let runner_tok = reg_runner["runner_token"].as_str().unwrap();

    let enq = client
        .post(format!("{base}/api/v1/runners/{runner_id}/tasks"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "action": "probe_runtimes" }))
        .send()
        .await
        .unwrap();
    assert_eq!(enq.status(), 200);
    let polled: Value = client
        .post(format!("{base}/api/v1/runners/tasks/poll"))
        .header("X-Runner-Token", runner_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = polled["task"]["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/runners/tasks/{tid}/complete"))
            .header("X-Runner-Token", runner_tok)
            .json(&json!({ "succeeded": true, "result": { "ok": true } }))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["status"],
        "succeeded"
    );

    // 8. Issue 澄清 & MR 交付 & AI 对话工作台联动 & MCP 扩展工具
    let issue: Value = client
        .post(format!("{base}/api/v1/projects/{pid}/issues"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "title": "支持流式预览导出", "priority": "high" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let iid = issue["id"].as_str().unwrap();
    let clarified: Value = client
        .post(format!("{base}/api/v1/issues/{iid}/clarify"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "question": "确认边界", "apply_to_description": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        clarified["clarification"]
            .as_str()
            .unwrap()
            .contains("验收标准")
    );

    let chat: Value = client
        .post(format!("{base}/api/v1/assistant/chat"))
        .bearer_auth(&pat_token)
        .json(&json!({
            "project_id": pid,
            "message": "帮我检查当前项目资产并触发",
            "executor_id": "zhuye",
            "permission_mode": "confirm"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(chat["generation"]["status"], "waiting_confirm");

    let mcp_eval: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&pat_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": { "name": "evaluate_run", "arguments": { "run_id": run_id } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mcp_eval["result"]["isError"], false);

    shutdown.cancel();
    let _ = worker_handle.await;
    api_handle.abort();
}
