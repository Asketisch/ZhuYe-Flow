#![deny(warnings)]
//! 内置 ToolHub 与动态能力扩展控制面 API + RBAC + MCP 端到端测试（全离线）。

use std::path::PathBuf;

use flow_api::{ApiConfig, AppState, build_router};
use flow_domain::CredentialVault;
use flow_storage::{PgStorage, StorageConfig};
use serde_json::{Value, json};
use uuid::Uuid;

fn pg_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow".to_string()
    })
}

async fn create_and_login_user(
    storage: &PgStorage,
    client: &reqwest::Client,
    base: &str,
    email: &str,
    platform_role: &str,
) -> (String, String) {
    let pw_hash = flow_api::auth::hash_password_for_cli("Password123!").unwrap();
    let user = storage
        .users()
        .create_user(email, email, &pw_hash, platform_role)
        .await
        .unwrap();
    let resp = client
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({
            "email": email,
            "password": "Password123!",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    (
        body["access_token"].as_str().unwrap().to_string(),
        user.id.to_string(),
    )
}

#[tokio::test]
async fn toolhub_rest_rbac_governance_and_mcp_e2e() {
    let artifacts_dir = tempfile::tempdir().unwrap();
    let db_url = pg_url();
    let master_key = "zhuye-flow-toolhub-e2e-master-key";

    let storage = PgStorage::connect(&StorageConfig {
        database_url: db_url.clone(),
        artifact_root_dir: artifacts_dir.path().to_path_buf(),
    })
    .await
    .expect("需要可用的 PostgreSQL 17");
    storage.migrate().await.unwrap();

    // 使用内置 templates 目录显式验证种子工具与 builtin-tool-forge 蓝图可完整加载入库
    let templates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("templates");
    let tools_dir = templates_dir.join("tools");
    for entry in std::fs::read_dir(&tools_dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            let spec: flow_protocol::ToolHubSpec =
                toml::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            storage
                .toolhub()
                .upsert_tool_and_version(flow_storage::UpsertToolHubParams {
                    project_id: None,
                    spec: &spec,
                    artifact_uri: None,
                    artifact_sha256: None,
                    test_report: json!({ "seeded": true }),
                    changelog: "seed",
                    source_run_id: None,
                    actor_id: None,
                    is_builtin: true,
                    publish_now: true,
                })
                .await
                .unwrap();
        }
    }
    let forge_toml =
        std::fs::read_to_string(templates_dir.join("sops/builtin-tool-forge.toml")).unwrap();
    let forge_ir = flow_domain::parse_and_validate_toml(&forge_toml).unwrap();
    storage
        .workflows()
        .upsert_workflow(None, true, None, &forge_toml, &forge_ir, None, true)
        .await
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let app = build_router(AppState {
        storage: storage.clone(),
        vault: CredentialVault::from_passphrase_or_hex(master_key, 1).unwrap(),
        config: ApiConfig {
            listen_addr: addr,
            database_url: db_url,
            artifact_root_dir: artifacts_dir.path().to_path_buf(),
            static_dir: None,
            jwt_secret: "toolhub-e2e-jwt".to_string(),
            master_key: master_key.to_string(),
        },
    });
    let api_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    let (admin_tok, _admin_id) = create_and_login_user(
        &storage,
        &client,
        &base,
        &format!("th_admin_{suffix}@example.com"),
        "platform_admin",
    )
    .await;
    let (outsider_tok, _outsider_id) = create_and_login_user(
        &storage,
        &client,
        &base,
        &format!("th_out_{suffix}@example.com"),
        "user",
    )
    .await;

    // 1. 创建项目
    let proj: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "slug": format!("th-proj-{suffix}"),
            "name": "ToolHub Test Project",
            "description": "e2e"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let proj_id = proj["id"].as_str().unwrap();

    // 2. 列出内置种子工具
    let list_body: Value = client
        .get(format!("{base}/api/v1/toolhub/tools?project_id={proj_id}"))
        .bearer_auth(&admin_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let keys: Vec<&str> = list_body["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["key"].as_str())
        .collect();
    assert!(keys.contains(&"json-schema-validator"));
    assert!(keys.contains(&"markdown-brief-assembler"));
    assert!(keys.contains(&"http-json-probe"));

    // 3. 静态校验端点（拦截非法 key 与不合规定义）
    let bad_val: Value = client
        .post(format!("{base}/api/v1/toolhub/validate"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "project_id": proj_id,
            "spec": {
                "key": "Bad_Key",
                "name": "Bad",
                "version": "not-semver",
                "description": "x",
                "runtime": { "runtime_kind": "script", "language": "python", "entrypoint_code": "" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bad_val["valid"], false);
    assert!(!bad_val["errors"].as_array().unwrap().is_empty());

    // 4. 注册 v1.0.0 -> 升级 v1.1.0 -> 回滚 v1.0.0 -> 废弃
    let custom_key = format!("custom-fmt-{suffix}");
    let v1: Value = client
        .post(format!("{base}/api/v1/toolhub/tools"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "project_id": proj_id,
            "publish_now": true,
            "changelog": "初始版本",
            "spec": {
                "key": custom_key,
                "name": "自定义格式化工具",
                "version": "1.0.0",
                "description": "格式化文本",
                "runtime": { "runtime_kind": "script", "language": "python", "entrypoint_code": "print('{\"v\":1}')" },
                "test_cases": [{ "name": "t1", "input": {}, "expect_ok": true, "expect_text_contains": ["1"] }]
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tool_id = v1["id"].as_str().unwrap();
    assert_eq!(v1["published_version"], "1.0.0");

    let v2: Value = client
        .post(format!("{base}/api/v1/toolhub/tools"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "project_id": proj_id,
            "publish_now": true,
            "changelog": "升级 v1.1.0",
            "spec": {
                "key": custom_key,
                "name": "自定义格式化工具",
                "version": "1.1.0",
                "description": "格式化文本 v2",
                "runtime": { "runtime_kind": "script", "language": "python", "entrypoint_code": "print('{\"v\":2}')" },
                "test_cases": [{ "name": "t1", "input": {}, "expect_ok": true, "expect_text_contains": ["2"] }]
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v2["published_version"], "1.1.0");

    let rolled: Value = client
        .post(format!("{base}/api/v1/toolhub/tools/{tool_id}/rollback"))
        .bearer_auth(&admin_tok)
        .json(&json!({ "version": "1.0.0" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rolled["published_version"], "1.0.0");

    // 5. 项目治理策略读写 & RBAC 越权拦截
    let put_pol = client
        .put(format!("{base}/api/v1/projects/{proj_id}/toolhub-policy"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "auto_publish_on_green": true,
            "require_plan_approval": false,
            "allow_wasm": true,
            "allow_network_tools": true,
            "default_forge_workflow_key": "builtin-tool-forge"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_pol.status(), 200);

    let out_pol = client
        .get(format!("{base}/api/v1/projects/{proj_id}/toolhub-policy"))
        .bearer_auth(&outsider_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(out_pol.status(), 403);

    let out_tool = client
        .get(format!("{base}/api/v1/toolhub/tools/{tool_id}"))
        .bearer_auth(&outsider_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(out_tool.status(), 403);

    let out_global_create = client
        .post(format!("{base}/api/v1/toolhub/tools"))
        .bearer_auth(&outsider_tok)
        .json(&json!({
            "project_id": null,
            "spec": {
                "key": "forbidden-global",
                "name": "No",
                "version": "1.0.0",
                "description": "No",
                "runtime": { "runtime_kind": "script", "language": "python", "entrypoint_code": "print(1)" },
                "test_cases": [{ "name": "t1", "input": {}, "expect_ok": true, "expect_text_contains": ["1"] }]
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(out_global_create.status(), 403);

    // 6. MCP 网关工具发现与触发独立造工具工作流
    let mcp_list: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&admin_tok)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mcp_names: Vec<&str> = mcp_list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(mcp_names.contains(&"list_toolhub"));
    assert!(mcp_names.contains(&"get_toolhub_tool"));
    assert!(mcp_names.contains(&"request_tool_forge"));
    assert!(mcp_names.contains(&"list_capability_requests"));

    let mcp_forge: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&admin_tok)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "request_tool_forge",
                "arguments": {
                    "project_id": proj_id,
                    "title": "MCP 发起的 JSON 摘要工具",
                    "problem_statement": "需要把复杂 JSON 摘要为 Markdown 表格",
                    "desired_tool_key": format!("mcp-summary-{suffix}"),
                    "suggested_runtime": "composite",
                    "mode": "async"
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        mcp_forge["error"].is_null(),
        "MCP request_tool_forge 报错: {mcp_forge}"
    );
    let text = mcp_forge["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["request"]["status"], "forging");
    assert!(parsed["forge_run"]["id"].as_str().is_some());

    api_handle.abort();
}
