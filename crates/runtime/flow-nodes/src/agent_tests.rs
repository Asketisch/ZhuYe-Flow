//! `AgentNodeExecutor` 单元测试。

use std::sync::Arc;

use flow_harness::HarnessRegistry;
use flow_protocol::{AgentSelfLoopPolicy, VerificationGate, WorkflowIr, WorkflowSnapshot};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;

#[tokio::test]
async fn agent_self_loop_retries_verification_until_exhausted() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ok.flag");
    let (tx, _rx) = mpsc::channel(32);

    let node = NodeSpec {
        id: "coder".to_string(),
        title: "编码实现".to_string(),
        kind: NodeKind::Agent {
            role_ref: None,
            harness: Some("mock".to_string()),
            model: Some("mock".to_string()),
            effort: None,
            node_prompt: Some("实现功能 [[mock:output=attempted]]".to_string()),
            verification: vec![VerificationGate {
                name: "flag-check".to_string(),
                commands: vec![format!("test -f {}", marker.display())],
                required: true,
            }],
            self_loop: Some(AgentSelfLoopPolicy {
                enabled: true,
                max_iterations: 2,
                on_exhausted: "human".to_string(),
            }),
            toolhub_tools: vec![],
            capability_policy: None,
            subflow_policy: None,
            runtime_override: Default::default(),
        },
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: Default::default(),
        policy: Default::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };

    let ctx = NodeRunContext {
        run_id: uuid::Uuid::new_v4(),
        attempt: 1,
        rendered_config: serde_json::json!({}),
        workflow_vars: BTreeMap::new(),
        env: BTreeMap::new(),
        snapshot: WorkflowSnapshot {
            workflow: WorkflowIr {
                schema_version: "v1".to_string(),
                key: "test".to_string(),
                name: "test".to_string(),
                description: String::new(),
                extends: None,
                metadata: Default::default(),
                requirements: vec![],
                defaults: BTreeMap::new(),
                sandbox: Default::default(),
                nodes: vec![node.clone()],
                edges: vec![],
                finally_nodes: vec![],
                manager: None,
                capability_policy: None,
                subflow_policy: None,
            },
            roles: BTreeMap::new(),
            skills: BTreeMap::new(),
            mcp_servers: BTreeMap::new(),
            rules: BTreeMap::new(),
            toolhub_tools: BTreeMap::new(),
            runtime_profiles: Default::default(),
            sandbox_profiles: Default::default(),
            frozen_at: Utc::now(),
        },
        workspace_dir: dir.path().to_path_buf(),
        scratch_dir: dir.path().join(".scratch"),
        artifact_root_dir: None,
        sandbox: crate::ActiveSandbox::from_spec(
            &flow_protocol::SandboxSpec {
                driver: "passthrough".to_string(),
                ..Default::default()
            },
            dir.path(),
        ),
        harnesses: Arc::new(HarnessRegistry::with_defaults()),
        event_tx: tx,
        cancel: CancellationToken::new(),
    };

    let out = AgentNodeExecutor.execute(&node, ctx).await.unwrap();
    let gate = out.gate_result.unwrap();
    assert_eq!(gate.decision, GateDecision::Human);
    assert_eq!(gate.findings.len(), 1);
    assert_eq!(out.usage.input_tokens, 2);
}
