#![deny(warnings)]
//! 外部 CLI Harness 离线沙箱集成测试（验证 HOME 隔离、宿主环境变量清洗、stream-json 归一化与门禁回收）。

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use flow_harness::external::{CustomCliHarness, ExternalCliHarness, ExternalProvider};
use flow_harness::{AgentHarness, HarnessInvocation, HarnessRegistry, MemoryGateSink};
use flow_protocol::{
    AgentHookSpec, AgentRoleSpec, CustomHarnessSpec, FlowEventCategory, GateDecision,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[test]
fn registry_includes_native_mock_and_all_external_providers() {
    let reg = HarnessRegistry::with_defaults();
    let ids: Vec<String> = reg.list_capabilities().into_iter().map(|c| c.id).collect();
    for expected in [
        "zhuye",
        "mock",
        "claude-code",
        "codex",
        "cursor",
        "opencode",
        "gemini-cli",
        "acp",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "缺少 harness: {expected}"
        );
    }
}

#[tokio::test]
async fn external_cli_isolates_home_scrubs_env_deduplicates_output_and_runs_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("mock-claude.sh");
    let leak_marker = dir.path().join("seen_host_secret.txt");
    let hook_marker = dir.path().join("hook_ran.txt");

    let script = format!(
        r#"#!/usr/bin/env sh
set -eu
if [ -n "${{HOST_SECRET_SHOULD_NOT_LEAK:-}}" ]; then
  echo "$HOST_SECRET_SHOULD_NOT_LEAK" > "{leak_marker}"
fi
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"sess-e2e-42"}}'
printf '%s\n' '{{"type":"tool_use","name":"read","input":{{"path":"README.md"}}}}'
printf '%s\n' '{{"type":"content_block_delta","delta":{{"text":"done_"}}}}'
printf '%s\n' '{{"type":"content_block_delta","delta":{{"text":"summary"}}}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"done_summary"}}],"usage":{{"input_tokens":80,"output_tokens":20}}}}}}'
printf '%s\n' '{{"type":"result","session_id":"sess-e2e-42","result":"done_summary","usage":{{"input_tokens":80,"output_tokens":20}},"total_cost_usd":0.002}}'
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
    let (tx, mut rx) = mpsc::channel(64);
    let scratch = dir.path().join("scratch");
    let inv = HarnessInvocation {
        run_id: Uuid::new_v4(),
        node_id: "ext_reviewer".to_string(),
        prompt: "执行只读审校".to_string(),
        workspace_dir: dir.path().to_path_buf(),
        scratch_dir: scratch.clone(),
        model: Some("claude-sonnet".to_string()),
        effort: Some("high".to_string()),
        resume_session_id: None,
        extra_args: vec![],
        role: Some(AgentRoleSpec {
            key: "rev".to_string(),
            name: "Reviewer".to_string(),
            hooks: vec![AgentHookSpec {
                id: "h1".to_string(),
                name: "precheck".to_string(),
                event: "session_start".to_string(),
                matcher: None,
                language: "shell".to_string(),
                script: format!("echo ok > '{}'", hook_marker.display()),
                timeout_secs: 10,
            }],
            ..AgentRoleSpec::default()
        }),
        readonly: true,
        skills: vec![],
        mcp_servers: vec![],
        rules: vec![],
        allowed_tools: vec![],
        denied_tools: vec![],
        enabled_plugins: vec![],
        disabled_plugins: vec![],
        toolhub_tools: vec![],
        toolhub_catalog: vec![],
        allow_dynamic_tool_request: false,
        allow_dynamic_subflow: false,
        allowed_subflows: vec![],
        artifact_root_dir: None,
        docker_container: None,
        workflow_vars: BTreeMap::from([("branch".into(), serde_json::json!("develop"))]),
        env: BTreeMap::from([("ALLOWED_RUN_VAR".into(), "ok".into())]),
        gate_sink: sink.clone(),
        capability_sink: None,
        subflow_sink: None,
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
    assert!(hook_marker.exists(), "role.hooks session_start 必须执行");
    assert!(scratch.join("isolated_home/claude_mcp.json").exists());
    // 校验终态结果去重、用量防双计及 session_id 捕获
    assert_eq!(outcome.final_output, "done_summary");
    assert_eq!(outcome.usage.input_tokens, 80);
    assert_eq!(outcome.usage.output_tokens, 20);
    assert_eq!(outcome.session_id.as_deref(), Some("sess-e2e-42"));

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

#[tokio::test]
async fn custom_cli_harness_supports_stdin_prompt_and_plain_text_parser() {
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("custom-agent.sh");
    std::fs::write(
        &script_path,
        "#!/usr/bin/env sh\nset -eu\nINPUT=$(cat)\necho \"echo:$INPUT\"\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    let spec = CustomHarnessSpec {
        id: "my-custom-cli".to_string(),
        display_name: "My Custom CLI".to_string(),
        binary: script_path.to_string_lossy().into_owned(),
        args_template: vec![],
        prompt_mode: "stdin".to_string(),
        mcp_config_mode: "none".to_string(),
        stream_parser: "plain_text".to_string(),
        ..CustomHarnessSpec::default()
    };
    let harness = CustomCliHarness::new(spec);
    let sink = Arc::new(MemoryGateSink::new());
    let (tx, _rx) = mpsc::channel(16);
    let inv = HarnessInvocation {
        run_id: Uuid::new_v4(),
        node_id: "n_custom".to_string(),
        prompt: "hello-from-stdin".to_string(),
        workspace_dir: dir.path().to_path_buf(),
        scratch_dir: dir.path().join("scratch"),
        model: None,
        effort: None,
        resume_session_id: None,
        extra_args: vec![],
        role: None,
        readonly: false,
        skills: vec![],
        mcp_servers: vec![],
        rules: vec![],
        allowed_tools: vec![],
        denied_tools: vec![],
        enabled_plugins: vec![],
        disabled_plugins: vec![],
        toolhub_tools: vec![],
        toolhub_catalog: vec![],
        allow_dynamic_tool_request: false,
        allow_dynamic_subflow: false,
        allowed_subflows: vec![],
        artifact_root_dir: None,
        docker_container: None,
        workflow_vars: BTreeMap::new(),
        env: BTreeMap::new(),
        gate_sink: sink,
        capability_sink: None,
        subflow_sink: None,
        event_tx: tx,
        cancel: CancellationToken::new(),
    };
    let out = harness.execute(inv).await.unwrap();
    assert_eq!(out.final_output, "echo:hello-from-stdin");
}
