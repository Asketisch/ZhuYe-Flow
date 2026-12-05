#![deny(warnings)]
//! 外部 CLI Harness 离线沙箱集成测试（验证 HOME 隔离、宿主环境变量清洗、stream-json 归一化与门禁回收）。

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use flow_harness::external::{ExternalCliHarness, ExternalProvider};
use flow_harness::{AgentHarness, HarnessInvocation, HarnessRegistry, MemoryGateSink};
use flow_protocol::{FlowEventCategory, GateDecision};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[test]
fn registry_includes_native_mock_and_four_external_providers() {
    let reg = HarnessRegistry::with_defaults();
    let ids: Vec<String> = reg.list_capabilities().into_iter().map(|c| c.id).collect();
    for expected in [
        "zhuye",
        "mock",
        "claude-code",
        "codex",
        "cursor",
        "opencode",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "缺少 harness: {expected}"
        );
    }
}

#[tokio::test]
async fn external_cli_isolates_home_scrubs_env_and_normalizes_events() {
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("mock-claude.sh");
    let leak_marker = dir.path().join("seen_host_secret.txt");

    let script = format!(
        r#"#!/usr/bin/env sh
set -eu
if [ -n "${{HOST_SECRET_SHOULD_NOT_LEAK:-}}" ]; then
  echo "$HOST_SECRET_SHOULD_NOT_LEAK" > "{leak_marker}"
fi
printf '%s\n' '{{"type":"tool_use","name":"read","input":{{"path":"README.md"}}}}'
printf '%s\n' '{{"type":"assistant","text":"审校发现 1 项问题"}}'
printf '%s\n' '{{"type":"result","result":"done_summary","usage":{{"input_tokens":80,"output_tokens":20}},"total_cost_usd":0.002}}'
cat <<'EOF' > "$ZHUYE_FLOW_GATE_FILE"
{{"decision":"rework","reason":"补充回归测试","findings":[],"route":["fix_branch"]}}
EOF
"#,
        leak_marker = leak_marker.display()
    );
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    // 临时注入宿主敏感环境变量与自定义 CLI 路径
    unsafe {
        std::env::set_var("HOST_SECRET_SHOULD_NOT_LEAK", "top-secret-host-key");
        std::env::set_var("ZHUYE_FLOW_CLI_BIN_CLAUDE_CODE", &script_path);
    }

    let sink = Arc::new(MemoryGateSink::new());
    let (tx, mut rx) = mpsc::channel(32);
    let scratch = dir.path().join("scratch");
    let inv = HarnessInvocation {
        run_id: Uuid::new_v4(),
        node_id: "ext_reviewer".to_string(),
        prompt: "执行只读审校".to_string(),
        workspace_dir: dir.path().to_path_buf(),
        scratch_dir: scratch.clone(),
        model: Some("claude-sonnet".to_string()),
        effort: None,
        role: None,
        readonly: true,
        skills: vec![],
        mcp_servers: vec![],
        rules: vec![],
        docker_container: None,
        workflow_vars: BTreeMap::from([("branch".into(), serde_json::json!("develop"))]),
        env: BTreeMap::from([("ALLOWED_RUN_VAR".into(), "ok".into())]),
        gate_sink: sink.clone(),
        event_tx: tx,
        cancel: CancellationToken::new(),
    };

    let outcome = ExternalCliHarness::new(ExternalProvider::ClaudeCode)
        .execute(inv)
        .await
        .unwrap();

    unsafe {
        std::env::remove_var("HOST_SECRET_SHOULD_NOT_LEAK");
        std::env::remove_var("ZHUYE_FLOW_CLI_BIN_CLAUDE_CODE");
    }

    assert!(
        !leak_marker.exists(),
        "宿主未授权环境变量不得透传给外部 CLI"
    );
    assert!(scratch.join("isolated_home/claude_mcp.json").exists());
    assert!(outcome.final_output.contains("done_summary"));
    assert_eq!(outcome.usage.input_tokens, 80);
    assert_eq!(outcome.usage.output_tokens, 20);

    let gate = sink.take().unwrap();
    assert_eq!(gate.decision, GateDecision::Rework);
    assert_eq!(gate.route, vec!["fix_branch"]);

    let mut seen_tool = false;
    let mut seen_model = false;
    while let Ok(ev) = rx.try_recv() {
        if ev.category == FlowEventCategory::Tool {
            seen_tool = true;
        }
        if ev.category == FlowEventCategory::Model {
            seen_model = true;
        }
    }
    assert!(seen_tool && seen_model);
}
