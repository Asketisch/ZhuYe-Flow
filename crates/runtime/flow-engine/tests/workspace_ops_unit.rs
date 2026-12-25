#![deny(warnings)]
//! 工作区文件操作单元测试（树列表、乐观锁读写、搜索、命令执行与路径逃逸拦截）。

use std::collections::BTreeMap;

use flow_engine::workspace_fs::handle_dir_op;
use flow_nodes::ActiveSandbox;
use flow_protocol::SandboxSpec;
use serde_json::json;

#[tokio::test]
async fn workspace_fs_crud_optimistic_lock_search_exec_and_traversal_guard() {
    let dir = tempfile::tempdir().unwrap();
    // 单元测试夹具显式使用 passthrough，避免在无 Landlock ABI v3 的容器内核上失败（生产默认仍 fail-closed）。
    let spec = SandboxSpec {
        driver: "passthrough".to_string(),
        ..Default::default()
    };
    let sbx = ActiveSandbox::from_spec(&spec, dir.path());
    let env = BTreeMap::new();

    // 写入新文件并返回新 SHA-256
    let written = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "write_file",
        &json!({ "path": "src/app.txt", "content": "alpha\nbeta\n", "expected_sha256": "" }),
    )
    .await
    .unwrap();
    let sha1 = written["sha256"].as_str().unwrap().to_string();
    assert!(!sha1.is_empty());

    // 乐观锁冲突应被拒绝
    let conflict = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "write_file",
        &json!({ "path": "src/app.txt", "content": "stale", "expected_sha256": "deadbeef" }),
    )
    .await;
    assert!(conflict.is_err());
    assert!(conflict.unwrap_err().contains("SHA-256 冲突"));

    // 正确 SHA-256 允许覆盖写入
    let updated = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "write_file",
        &json!({ "path": "src/app.txt", "content": "alpha\ngamma_target\n", "expected_sha256": sha1 }),
    )
    .await
    .unwrap();
    assert_ne!(updated["sha256"], json!(sha1));

    // 读取、目录树与文本搜索
    let read = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "read_file",
        &json!({ "path": "src/app.txt" }),
    )
    .await
    .unwrap();
    assert_eq!(read["is_text"], json!(true));
    assert!(read["content"].as_str().unwrap().contains("gamma_target"));

    let tree = handle_dir_op(dir.path(), &sbx, None, &env, "tree", &json!({}))
        .await
        .unwrap();
    assert!(
        tree["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "src/app.txt")
    );

    let search = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "search",
        &json!({ "q": "gamma_target" }),
    )
    .await
    .unwrap();
    assert_eq!(search["hits"].as_array().unwrap().len(), 1);

    // 沙箱命令执行
    let exec = handle_dir_op(
        dir.path(),
        &sbx,
        None,
        &env,
        "exec",
        &json!({ "command": "cat src/app.txt" }),
    )
    .await
    .unwrap();
    assert_eq!(exec["exit_code"], json!(0));
    assert!(exec["stdout"].as_str().unwrap().contains("gamma_target"));

    // 目录穿越拦截
    assert!(
        handle_dir_op(
            dir.path(),
            &sbx,
            None,
            &env,
            "read_file",
            &json!({ "path": "../etc/passwd" }),
        )
        .await
        .is_err()
    );
}
