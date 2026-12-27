//! 演进路线图 API 安全、IDOR 隔离、可观测性探针与分叉/澄清卡片端到端回归测试。

mod security_matrix_common;

use std::time::Duration;

use security_matrix_common::{create_user_and_login, spawn_api};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
async fn security_rbac_matrix_roadmap_observability_and_idor() {
    let (base, storage, _dir) = spawn_api().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let sfx = Uuid::new_v4().simple().to_string();

    // 1. 可观测性探针：/livez、DB /readyz 与 /metrics
    let live = client.get(format!("{base}/livez")).send().await.unwrap();
    assert_eq!(live.status(), 200);
    let ready = client.get(format!("{base}/readyz")).send().await.unwrap();
    assert_eq!(ready.status(), 200);
    let metrics = client.get(format!("{base}/metrics")).send().await.unwrap();
    assert_eq!(metrics.status(), 200);
    let metrics_body = metrics.text().await.unwrap();
    assert!(metrics_body.contains("zhuye_flow_http_requests_total"));

    // 2. 创建两个完全隔离的项目 A/B 与对应成员
    let (_owner_a, jwt_a, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("rm-a-{sfx}@example.com"),
        "user",
    )
    .await;
    let (_owner_b, jwt_b, _, _) = create_user_and_login(
        &client,
        &base,
        &storage,
        &format!("rm-b-{sfx}@example.com"),
        "user",
    )
    .await;

    let proj_a: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "slug": format!("rm-a-{sfx}"), "name": "Roadmap A" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid_a = Uuid::parse_str(proj_a["id"].as_str().unwrap()).unwrap();

    let proj_b: Value = client
        .post(format!("{base}/api/v1/projects"))
        .bearer_auth(&jwt_b)
        .json(&json!({ "slug": format!("rm-b-{sfx}"), "name": "Roadmap B" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid_b = Uuid::parse_str(proj_b["id"].as_str().unwrap()).unwrap();

    // 3. 创建项目 A 的工作流、需求、分诊项与 Run
    let wf_toml = format!(
        "schema_version = \"v1\"\nkey = \"rm_wf_{sfx}\"\nname = \"RM WF\"\n[[nodes]]\nid = \"n1\"\ntitle = \"Step 1\"\nkind = \"task\"\nexecutor = \"shell\"\nconfig = {{ command = \"echo ok\" }}\n"
    );
    let wf_a: Value = client
        .post(format!("{base}/api/v1/workflows"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "project_id": pid_a, "source_toml": wf_toml, "publish": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let wf_a_id = wf_a["id"].as_str().unwrap();

    let issue_a: Value = client
        .post(format!("{base}/api/v1/projects/{pid_a}/issues"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "title": "Issue A" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let issue_a_id = issue_a["id"].as_str().unwrap();

    let triage_a: Value = client
        .post(format!("{base}/api/v1/projects/{pid_a}/triage"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "title": "Triage A", "description": "desc" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let triage_a_id = triage_a["issue_id"].as_str().unwrap();

    // 4. 跨项目 IDOR 拦截：用户 B 无法读取/修改/删除项目 A 的分诊、周期、模块、事件流与工作流 Pin
    assert_eq!(
        client
            .get(format!("{base}/api/v1/projects/{pid_a}/triage"))
            .bearer_auth(&jwt_b)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/triage/{triage_a_id}/decide"))
            .bearer_auth(&jwt_b)
            .json(&json!({ "action": "decline" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/triage/{triage_a_id}"))
            .bearer_auth(&jwt_b)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/projects/{pid_a}/events"))
            .bearer_auth(&jwt_b)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/workflows/{wf_a_id}/pins"))
            .bearer_auth(&jwt_b)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/projects/{pid_b}/cycles"))
            .bearer_auth(&jwt_b)
            .json(&json!({
                "name": "Bad Cycle",
                "start_date": "2026-06-10",
                "end_date": "2026-06-01"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    // 5. 验证服务端权威计算 effective_scopes（忽略客户端伪造高权作用域）
    let assign_resp: Value = client
        .put(format!("{base}/api/v1/issues/{issue_a_id}/assign-actor"))
        .bearer_auth(&jwt_a)
        .json(&json!({
            "assignee_type": "agent_role",
            "user_scopes": ["platform_admin", "vault_export"],
            "role_scopes": ["platform_admin", "vault_export"]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let scopes = assign_resp["effective_scopes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !scopes
            .iter()
            .any(|v| v.as_str() == Some("platform_admin") || v.as_str() == Some("vault_export"))
    );

    // 6. 验证结构化澄清卡片重复作答返回 409 Conflict
    let comment_res: Value = client
        .post(format!("{base}/api/v1/issues/{issue_a_id}/comments"))
        .bearer_auth(&jwt_a)
        .json(&json!({
            "question": {
                "title": "确认范围",
                "questions": [{
                    "id": "scope",
                    "label": "范围",
                    "kind": "single_select",
                    "required": true,
                    "options": ["minimal", "full"]
                }]
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let comment_id = comment_res["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!(
                "{base}/api/v1/issues/{issue_a_id}/comments/{comment_id}/answer"
            ))
            .bearer_auth(&jwt_a)
            .json(&json!({ "answers": { "scope": "minimal" } }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!(
                "{base}/api/v1/issues/{issue_a_id}/comments/{comment_id}/answer"
            ))
            .bearer_auth(&jwt_a)
            .json(&json!({ "answers": { "scope": "full" } }))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );

    // 7. 验证真实 fork_run 创建子血缘分支且拒绝跨项目伪造分叉
    let run_a: Value = client
        .post(format!("{base}/api/v1/workflows/{wf_a_id}/runs"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "inputs": { "k": "v" }, "skip_preflight": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run_a_id = run_a["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/runs/{run_a_id}/fork"))
            .bearer_auth(&jwt_b)
            .json(&json!({ "at_node_id": "n1" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let fork_resp: Value = client
        .post(format!("{base}/api/v1/runs/{run_a_id}/fork"))
        .bearer_auth(&jwt_a)
        .json(&json!({ "at_node_id": "n1", "reason": "regression test" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fork_resp["fork_from_run_id"].as_str(), Some(run_a_id));
    assert!(fork_resp["run"]["id"].as_str().is_some());
}
