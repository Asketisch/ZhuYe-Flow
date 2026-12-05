#![deny(warnings)]
//! 沙盒驱动与 CoW 克隆离线单元测试（无需 PostgreSQL）。

use std::collections::BTreeMap;

use flow_engine::sandbox_driver::{clone_workspace_cow, resolve_effective_driver};
use flow_protocol::{SandboxDriver, SandboxMode, SandboxSpec};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn clone_workspace_cow_copies_files_and_skips_scratch() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let dst_sub = dst.path().join("cloned");

    std::fs::write(src.path().join("seed.txt"), "hello-seed").unwrap();
    std::fs::create_dir_all(src.path().join("nested")).unwrap();
    std::fs::write(src.path().join("nested/data.json"), "{\"ok\":true}").unwrap();
    std::fs::create_dir_all(src.path().join(".zhuye_flow_scratch")).unwrap();
    std::fs::write(src.path().join(".zhuye_flow_scratch/temp.txt"), "skip-me").unwrap();

    clone_workspace_cow(src.path(), &dst_sub).await.unwrap();

    assert_eq!(
        std::fs::read_to_string(dst_sub.join("seed.txt")).unwrap(),
        "hello-seed"
    );
    assert_eq!(
        std::fs::read_to_string(dst_sub.join("nested/data.json")).unwrap(),
        "{\"ok\":true}"
    );
    assert!(!dst_sub.join(".zhuye_flow_scratch").exists());
}

#[tokio::test]
async fn passthrough_driver_and_init_commands_execute_cleanly() {
    let ws = tempfile::tempdir().unwrap();
    let resolved = resolve_effective_driver(SandboxDriver::Passthrough, false, false, ws.path())
        .await
        .unwrap();
    assert_eq!(resolved, SandboxDriver::Passthrough);

    let spec = SandboxSpec {
        mode: SandboxMode::Ephemeral,
        driver: "passthrough".to_string(),
        init_commands: vec!["echo initialized > .init_ok".to_string()],
        ..Default::default()
    };
    let active = flow_nodes::ActiveSandbox::from_spec(&spec, ws.path());
    flow_engine::sandbox_driver::execute_init_commands(
        &active,
        &spec.init_commands,
        &BTreeMap::new(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(ws.path().join(".init_ok"))
            .unwrap()
            .trim(),
        "initialized"
    );
}
