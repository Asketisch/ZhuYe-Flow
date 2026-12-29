//! MockHarness 单元测试（从 `mock.rs` 拆分以维持单文件行数上限）。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use flow_protocol::GateDecision;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::MockHarness;
use crate::{AgentHarness, HarnessError, HarnessInvocation, MemoryGateSink};

fn make_inv(prompt: &str, ws: std::path::PathBuf) -> (HarnessInvocation, Arc<MemoryGateSink>) {
    let sink = Arc::new(MemoryGateSink::new());
    let (tx, _rx) = mpsc::channel(32);
    let inv = HarnessInvocation {
        run_id: Uuid::new_v4(),
        node_id: "n1".to_string(),
        prompt: prompt.to_string(),
        workspace_dir: ws.clone(),
        scratch_dir: ws.join(".scratch"),
        model: Some("mock".to_string()),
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
        gate_sink: sink.clone(),
        capability_sink: None,
        subflow_sink: None,
        event_tx: tx,
        cancel: CancellationToken::new(),
    };
    (inv, sink)
}

#[tokio::test]
async fn mock_routes_writes_and_reports_usage() {
    let dir = tempfile::tempdir().unwrap();
    let (inv, sink) = make_inv(
        "执行任务 [[mock:write:out/hello.txt:world]] [[mock:route=fast,docs]] [[mock:output=done]] [[mock:usage=120,45]]",
        dir.path().to_path_buf(),
    );
    let out = MockHarness::new().execute(inv).await.unwrap();
    assert_eq!(out.final_output, "done");
    assert_eq!(out.usage.input_tokens, 120);
    assert_eq!(out.usage.output_tokens, 45);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out/hello.txt")).unwrap(),
        "world"
    );
    let gate = sink.take().unwrap();
    assert_eq!(gate.decision, GateDecision::Pass);
    assert_eq!(gate.route, vec!["fast", "docs"]);
}

#[tokio::test]
async fn mock_rework_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let (inv, sink) = make_inv("[[mock:rework:单测失败]]", dir.path().to_path_buf());
    MockHarness::new().execute(inv).await.unwrap();
    let gate = sink.take().unwrap();
    assert_eq!(gate.decision, GateDecision::Rework);
    assert_eq!(gate.reason, "单测失败");
    assert_eq!(gate.findings.len(), 1);

    let (inv2, _) = make_inv("[[mock:delay_ms=5000]]", dir.path().to_path_buf());
    let cancel = inv2.cancel.clone();
    let h = tokio::spawn(async move { MockHarness::new().execute(inv2).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    cancel.cancel();
    assert!(matches!(h.await.unwrap(), Err(HarnessError::Cancelled)));
}
