//! API 安全与越权矩阵端到端集成测试（覆盖 S1–S3、H1–H5、H7、H8、M1、M4、M5、M7、M8、L5）。

mod security_matrix_common;

use std::time::Duration;

use flow_domain::CredentialVault;
use flow_protocol::CredentialScope;
use security_matrix_common::{TEST_MASTER_KEY, create_user_and_login, spawn_api};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
async fn security_rbac_matrix_core_auth_and_preview() {
    let (base, storage, _dir) = spawn_api().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let sfx = Uuid::new_v4().simple().to_string();

    // H2: 默认关闭注册应返回 403
    let reg_status = client
        .post(format!("{base}/api/v1/auth/register"))
        .json(&json!({
            "email": format!("blocked-{sfx}@example.com"),
            "display_name": "Blocked",
            "password": "Password123!"
        }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(reg_status, 403, "默认关闭注册必须返回 403");

    let (_admin_id, admin_jwt, _, admin_hdrs) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("sec-admin-{sfx}@example.com"),
        "platform_admin",
    )
    .await;
    let set_cookie = admin_hdrs
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    assert!(set_cookie.contains("HttpOnly"), "登录响应必须下发 HttpOnly Cookie");
    assert!(set_cookie.contains("zf_access_token="));

    let (_owner_id, owner_jwt, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("sec-owner-{sfx}@example.com"),
        "user",
    )
    .await;
    let (outsider_id, outsider_jwt, outsider_rt, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("sec-outsider-{sfx}@example.com"),
        "user",
    )
    .await;
    let (op_id, op_jwt, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("sec-op-{sfx}@example.com"),
        "user",
    )
    .await;

    let proj_a: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "slug": format!("sec-a-{sfx}"), "name": "Sec A" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid_a = Uuid::parse_str(proj_a["id"].as_str().unwrap()).unwrap();
    client
        .put(format!("{base}/api/v1/projects/{pid_a}/members"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "user_id": op_id, "role": "operator" }))
        .send()
        .await
        .unwrap();

    let wf_toml = format!(
        "schema_version = \"v1\"\nkey = \"sec_wf_{sfx}\"\nname = \"Sec WF\"\n[[nodes]]\nid = \"n1\"\ntitle = \"Step\"\nkind = \"task\"\nexecutor = \"shell\"\nconfig = {{ command = \"echo ok\" }}\n"
    );
    let wf_a: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "project_id": pid_a, "source_toml": wf_toml, "publish": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_a_id = Uuid::parse_str(wf_a["id"].as_str().expect("wf_a should have id")).unwrap();
    let wf_global: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&admin_jwt)
        .json(&json!({ "project_id": null, "source_toml": wf_toml, "publish": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_global_id = Uuid::parse_str(wf_global["id"].as_str().unwrap()).unwrap();

    // M8: Operator 无权 skip_preflight
    assert_eq!(
        client
            .post(format!("{base}/api/v1/workflows/{wf_a_id}/runs"))
            .bearer_auth(&op_jwt)
            .json(&json!({ "inputs": {}, "skip_preflight": true }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // H5: 普通用户不得读取未发布全局草稿或触发全局工作流
    assert_eq!(
        client
            .get(format!("{base}/api/v1/workflows/{wf_global_id}"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/workflows/{wf_global_id}/runs"))
            .bearer_auth(&outsider_jwt)
            .json(&json!({ "inputs": {} }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // S1: 站点预览 401 / 403 / CSP sandbox + nosniff
    let run_a: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_a_id}/runs"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "inputs": {}, "skip_preflight": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_a_id = Uuid::parse_str(run_a["id"].as_str().unwrap()).unwrap();
    storage
        .blob_store()
        .put_bytes(run_a_id, "preview/index.html", b"<html><script>alert(1)</script></html>")
        .await
        .unwrap();
    storage
        .previews_mrs()
        .upsert_preview(
            run_a_id,
            Some(pid_a),
            "n1",
            "preview",
            "index.html",
            false,
            &format!("local://{run_a_id}/preview"),
            1,
            38,
            "ready",
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/v1/runs/{run_a_id}/preview/site/"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/runs/{run_a_id}/preview/site/"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let ok_prev = client
        .get(format!("{base}/api/v1/runs/{run_a_id}/preview/site/"))
        .bearer_auth(&owner_jwt)
        .send()
        .await
        .unwrap();
    assert_eq!(ok_prev.status(), 200);
    let csp = ok_prev
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(csp.contains("sandbox") && !csp.contains("allow-scripts"), "实际 CSP: {csp}");
    assert_eq!(
        ok_prev.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // M1: 非 WS 路径拒绝 query ?token=
    assert_eq!(
        client
            .get(format!("{base}/api/v1/auth/me?token={owner_jwt}"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // H1: 受限 PAT（project_id + ["read"]）
    let pat_resp: Value = client
        .post(format!("{base}/api/v1/auth/api-tokens"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "name": "ro-a", "project_id": pid_a, "scopes": ["read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pat_ro = pat_resp["token"].as_str().unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/v1/runs?project_id={pid_a}"))
            .bearer_auth(pat_ro)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/workflows/{wf_a_id}/runs"))
            .bearer_auth(pat_ro)
            .json(&json!({ "inputs": {} }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // S2: 禁用账号后 JWT 与 Refresh 立即返回 401
    assert_eq!(
        client
            .post(format!("{base}/api/v1/platform/accounts/{outsider_id}/disable"))
            .bearer_auth(&admin_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/auth/me"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/auth/refresh"))
            .json(&json!({ "refresh_token": outsider_rt }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
}

#[tokio::test]
async fn security_rbac_matrix_extensions_ssrf_and_stubs() {
    let (base, storage, _dir) = spawn_api().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let sfx = Uuid::new_v4().simple().to_string();

    let (owner_id, owner_jwt, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("ext-owner-{sfx}@example.com"),
        "user",
    )
    .await;
    let (_outsider_id, outsider_jwt, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("ext-out-{sfx}@example.com"),
        "user",
    )
    .await;

    let proj_a: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "slug": format!("ext-a-{sfx}"), "name": "Ext A" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid_a = Uuid::parse_str(proj_a["id"].as_str().unwrap()).unwrap();
    let proj_b: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&outsider_jwt)
        .json(&json!({ "slug": format!("ext-b-{sfx}"), "name": "Ext B" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid_b = Uuid::parse_str(proj_b["id"].as_str().unwrap()).unwrap();

    let wf_toml = format!(
        "schema_version = \"v1\"\nkey = \"ext_wf_{sfx}\"\nname = \"Ext WF\"\n[[nodes]]\nid = \"n1\"\ntitle = \"Step\"\nkind = \"task\"\nexecutor = \"shell\"\nconfig = {{ command = \"echo ok\" }}\n"
    );
    let wf_a: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "project_id": pid_a, "source_toml": wf_toml, "publish": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_a_id = Uuid::parse_str(wf_a["id"].as_str().expect("wf_a should have id")).unwrap();
    let run_a: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_a_id}/runs"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "inputs": {}, "skip_preflight": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_a_id = Uuid::parse_str(run_a["id"].as_str().unwrap()).unwrap();

    // H8 & M7
    assert_eq!(client.post(format!("{base}/api/v1/runners/bind-codes")).bearer_auth(&outsider_jwt).json(&json!({ "label": "r" })).send().await.unwrap().status(), 403);
    assert_eq!(client.get(format!("{base}/api/v1/platform/hosts")).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);

    // S3: eval, room, MR, rule, bot, deliveries
    assert_eq!(client.get(format!("{base}/api/v1/runs/{run_a_id}/eval")).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);
    let room_a = storage.notifications().create_room(pid_a, "Room", "", "", owner_id).await.unwrap();
    assert_eq!(client.get(format!("{base}/api/v1/rooms/{}/messages", room_a.id)).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);
    assert_eq!(client.post(format!("{base}/api/v1/rooms/{}/messages", room_a.id)).bearer_auth(&outsider_jwt).json(&json!({ "content": "x" })).send().await.unwrap().status(), 403);
    let mr_a = storage.previews_mrs().create_mr_delivery(pid_a, None, Some(run_a_id), None, "https://example.com/mr/1", "f", "m", "T", Some(owner_id)).await.unwrap();
    assert_eq!(client.post(format!("{base}/api/v1/mrs/{}/sync", mr_a.id)).bearer_auth(&outsider_jwt).json(&json!({ "status": "merged" })).send().await.unwrap().status(), 403);
    let rule_a = storage.catalog().upsert_rule(Some(pid_a), &flow_protocol::RuleSpec { key: format!("r-{sfx}"), name: "R".into(), description: "".into(), content: "c".into(), priority: 1, shared: false }, false).await.unwrap();
    assert_eq!(client.delete(format!("{base}/api/v1/rules/{}", rule_a.id)).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);

    // H4: Webhook 跨项目绑定与删除
    let wh_a: Value = client.post(format!("{base}/api/v1/projects/{pid_a}/webhooks")).bearer_auth(&owner_jwt).json(&json!({ "workflow_id": wf_a_id, "name": "wh" })).send().await.unwrap().json().await.unwrap();
    let wh_a_id = wh_a["webhook"]["id"].as_str().unwrap();
    assert_eq!(client.post(format!("{base}/api/v1/projects/{pid_b}/webhooks")).bearer_auth(&outsider_jwt).json(&json!({ "workflow_id": wf_a_id, "name": "evil" })).send().await.unwrap().status(), 404);
    assert_eq!(client.delete(format!("{base}/api/v1/projects/{pid_b}/webhooks/{wh_a_id}")).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 404);

    // H7: KB 探测与 bot 测试均拒绝内网/元数据 URL，且拒绝跨项目
    let conn = storage.knowledge().create_connector("project", Some(pid_a), Some(owner_id), "weknora", "kb", "", "http://169.254.169.254/latest/meta-data/", "k1", json!({}), None, 1).await.unwrap();
    assert_eq!(client.post(format!("{base}/api/v1/knowledge/connectors/{}/check", conn.id)).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);
    assert_eq!(client.post(format!("{base}/api/v1/knowledge/connectors/{}/check", conn.id)).bearer_auth(&owner_jwt).send().await.unwrap().status(), 400);

    let vault = CredentialVault::from_passphrase_or_hex(TEST_MASTER_KEY, 1).unwrap();
    let bot_id = Uuid::new_v4();
    let sealed_url = vault.encrypt_hex(bot_id, CredentialScope::ProjectShared, "http://127.0.0.1:9/").unwrap();
    storage.notifications().create_bot(bot_id, Some(pid_a), Some(owner_id), "project", "webhook", "ssrf", &sealed_url, None, 1, json!([]), "", "confirm").await.unwrap();
    assert_eq!(client.post(format!("{base}/api/v1/notification-bots/{bot_id}/test")).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);
    assert_eq!(client.post(format!("{base}/api/v1/notification-bots/{bot_id}/test")).bearer_auth(&owner_jwt).send().await.unwrap().status(), 400);
    assert_eq!(client.post(format!("{base}/api/v1/notification-bots")).bearer_auth(&outsider_jwt).json(&json!({ "scope": "project", "channel": "webhook", "name": "no-pid", "webhook_url": "https://example.com" })).send().await.unwrap().status(), 400);
    let out_bots: Value = client.get(format!("{base}/api/v1/notification-bots")).bearer_auth(&outsider_jwt).send().await.unwrap().json().await.unwrap();
    assert!(!out_bots["items"].as_array().unwrap().iter().any(|b| b["id"].as_str() == Some(&bot_id.to_string())));
    assert_eq!(client.get(format!("{base}/api/v1/notification-deliveries?bot_id={bot_id}")).bearer_auth(&outsider_jwt).send().await.unwrap().status(), 403);

    // M4, M5 & L5
    let prop = storage.eval_evolution().create_proposal(pid_a, None, "rule", None, "r1", 2, "t", json!({}), "x", json!({}), owner_id).await.unwrap();
    assert_eq!(client.post(format!("{base}/api/v1/evolution/proposals/{}/replay", prop.id)).bearer_auth(&owner_jwt).send().await.unwrap().status(), 501);
    assert_eq!(client.post(format!("{base}/api/v1/knowledge/search")).bearer_auth(&owner_jwt).json(&json!({ "project_id": pid_a, "query": "test" })).send().await.unwrap().status(), 501);
    assert_eq!(client.post(format!("{base}/api/v1/mcp")).bearer_auth(&owner_jwt).json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" })).send().await.unwrap().status(), 308);
}
