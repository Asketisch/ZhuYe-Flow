//! API 安全与越权矩阵端到端集成测试（覆盖 S1–S3、H1–H5、H7、H8、M1、M4、M5、M7、M8、L5）。

mod security_matrix_common;

use std::time::Duration;

use security_matrix_common::{create_user_and_login, spawn_api};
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
    assert!(
        set_cookie.contains("HttpOnly"),
        "登录响应必须下发 HttpOnly Cookie"
    );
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
        .put_bytes(
            run_a_id,
            "preview/index.html",
            b"<html><script>alert(1)</script></html>",
        )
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
    assert!(
        csp.contains("sandbox") && !csp.contains("allow-scripts"),
        "实际 CSP: {csp}"
    );
    assert_eq!(
        ok_prev
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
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
            .post(format!(
                "{base}/api/v1/platform/accounts/{outsider_id}/disable"
            ))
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
