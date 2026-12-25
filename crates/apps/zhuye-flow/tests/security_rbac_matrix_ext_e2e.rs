//! API 扩展安全与越权矩阵端到端集成测试（覆盖 H4、H7、H8、M4、M5、M7、L5 与多域跨项目 IDOR）。

mod security_matrix_common;

use std::time::Duration;

use flow_domain::CredentialVault;
use flow_protocol::CredentialScope;
use security_matrix_common::{TEST_MASTER_KEY, create_user_and_login, spawn_api};
use serde_json::{Value, json};
use uuid::Uuid;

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
    assert_eq!(
        client
            .post(format!("{base}/api/v1/runners/bind-codes"))
            .bearer_auth(&outsider_jwt)
            .json(&json!({ "label": "r" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/platform/hosts"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // S3: eval, room, MR, rule, bot, deliveries
    assert_eq!(
        client
            .get(format!("{base}/api/v1/runs/{run_a_id}/eval"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let room_a = storage
        .notifications()
        .create_room(pid_a, "Room", "", "", owner_id)
        .await
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/v1/rooms/{}/messages", room_a.id))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/rooms/{}/messages", room_a.id))
            .bearer_auth(&outsider_jwt)
            .json(&json!({ "content": "x" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let mr_a = storage
        .previews_mrs()
        .create_mr_delivery(
            pid_a,
            None,
            Some(run_a_id),
            None,
            "https://example.com/mr/1",
            "f",
            "m",
            "T",
            Some(owner_id),
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/mrs/{}/sync", mr_a.id))
            .bearer_auth(&outsider_jwt)
            .json(&json!({ "status": "merged" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let rule_a = storage
        .catalog()
        .upsert_rule(
            Some(pid_a),
            &flow_protocol::RuleSpec {
                key: format!("r-{sfx}"),
                name: "R".into(),
                description: "".into(),
                content: "c".into(),
                priority: 1,
                shared: false,
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/rules/{}", rule_a.id))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // H4: Webhook 跨项目绑定与删除
    let wh_a: Value = client
        .post(format!("{base}/api/v1/projects/{pid_a}/webhooks"))
        .bearer_auth(&owner_jwt)
        .json(&json!({ "workflow_id": wf_a_id, "name": "wh" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wh_a_id = wh_a["webhook"]["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/projects/{pid_b}/webhooks"))
            .bearer_auth(&outsider_jwt)
            .json(&json!({ "workflow_id": wf_a_id, "name": "evil" }))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/projects/{pid_b}/webhooks/{wh_a_id}"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // H7: KB 探测与 bot 测试均拒绝内网/元数据 URL，且拒绝跨项目
    let conn = storage
        .knowledge()
        .create_connector(
            "project",
            Some(pid_a),
            Some(owner_id),
            "weknora",
            "kb",
            "",
            "http://169.254.169.254/latest/meta-data/",
            "k1",
            json!({}),
            None,
            1,
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .post(format!(
                "{base}/api/v1/knowledge/connectors/{}/check",
                conn.id
            ))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!(
                "{base}/api/v1/knowledge/connectors/{}/check",
                conn.id
            ))
            .bearer_auth(&owner_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    let vault = CredentialVault::from_passphrase_or_hex(TEST_MASTER_KEY, 1).unwrap();
    let bot_id = Uuid::new_v4();
    let sealed_url = vault
        .encrypt_hex(
            bot_id,
            CredentialScope::ProjectShared,
            "http://127.0.0.1:9/",
        )
        .unwrap();
    storage
        .notifications()
        .create_bot(
            bot_id,
            Some(pid_a),
            Some(owner_id),
            "project",
            "webhook",
            "ssrf",
            &sealed_url,
            None,
            1,
            json!([]),
            "",
            "confirm",
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/notification-bots/{bot_id}/test"))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/notification-bots/{bot_id}/test"))
            .bearer_auth(&owner_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/notification-bots"))
            .bearer_auth(&outsider_jwt)
            .json(&json!({
                "scope": "project",
                "channel": "webhook",
                "name": "no-pid",
                "webhook_url": "https://example.com"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let out_bots: Value = client
        .get(format!("{base}/api/v1/notification-bots"))
        .bearer_auth(&outsider_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !out_bots["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"].as_str() == Some(&bot_id.to_string()))
    );
    assert_eq!(
        client
            .get(format!(
                "{base}/api/v1/notification-deliveries?bot_id={bot_id}"
            ))
            .bearer_auth(&outsider_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // M4, M5 & L5
    let prop = storage
        .eval_evolution()
        .create_proposal(
            pid_a,
            None,
            "rule",
            None,
            "r1",
            2,
            "t",
            json!({}),
            "x",
            json!({}),
            owner_id,
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .post(format!(
                "{base}/api/v1/evolution/proposals/{}/replay",
                prop.id
            ))
            .bearer_auth(&owner_jwt)
            .send()
            .await
            .unwrap()
            .status(),
        501
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/knowledge/search"))
            .bearer_auth(&owner_jwt)
            .json(&json!({ "project_id": pid_a, "query": "test" }))
            .send()
            .await
            .unwrap()
            .status(),
        501
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/mcp"))
            .bearer_auth(&owner_jwt)
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
            .send()
            .await
            .unwrap()
            .status(),
        308
    );

    // 清理测试创建的未认领排队 Run，避免影响同库其他集成测试的 claim_next_run 队列断言。
    let _ = client
        .post(format!("{base}/api/v1/runs/{run_a_id}/cancel"))
        .bearer_auth(&owner_jwt)
        .send()
        .await;
}
