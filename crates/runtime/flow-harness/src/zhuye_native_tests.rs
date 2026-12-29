//! `ZhuYeNativeHarness` 单元测试：校验只读 PlanMode 拦截、Vault 凭据预注入、effort 透传与 rollout 产出。

use std::collections::BTreeMap;
use std::sync::Arc;

use flow_protocol::{AgentRoleSpec, GateDecision, SkillSpec};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zhuye_hooks::{HookContext, HookDecision, HookEvent};
use zhuye_protocol::PermissionMode;

use super::*;
use crate::MemoryGateSink;

#[tokio::test]
async fn readonly_role_prunes_write_tools_and_enforces_plan_mode_gate() {
    let dir = tempfile::tempdir().unwrap();
    let agent = Zhuye::builder("mock")
        .workspace(dir.path())
        .approvals(false)
        .plan_mode(true)
        .with_disabled_plugins(
            NON_NODE_DISABLED_PLUGINS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        )
        .build()
        .unwrap();
    let sink = Arc::new(MemoryGateSink::new());
    agent
        .thread()
        .tools()
        .register(Arc::new(SubmitGateResultTool::new(sink)));
    agent
        .thread()
        .tools()
        .register(Arc::new(WorkflowGetVarTool::new(BTreeMap::new())));
    agent
        .thread()
        .tools()
        .register(Arc::new(SubmitManagerDecisionTool::new(
            dir.path().join("manager_decision.json"),
        )));

    let retained = apply_tool_policy(&agent, None, true);
    assert!(retained.contains(&"submit_gate_result".to_string()));
    assert!(retained.contains(&"workflow_get_var".to_string()));
    assert!(retained.contains(&"submit_manager_decision".to_string()));
    assert!(!retained.contains(&"write".to_string()));
    assert!(!retained.contains(&"edit".to_string()));
    assert!(!retained.contains(&"ExitPlanMode".to_string()));
    assert!(agent.thread().tools().get("write").is_none());

    // 替换默认 PlanModeGate 后：只读模式应真实拦截写工具，同时放行工作流门禁工具。
    agent.thread().hook_engine().unregister("plan_mode_gate");
    agent
        .thread()
        .register_hook(PlanModeGate::with_allowlist(retained));
    assert_eq!(
        agent.thread().config().permission_mode(),
        PermissionMode::Plan
    );

    let hook_ctx = HookContext {
        session_id: agent.thread().config().session_id.unwrap_or_default(),
        turn_id: zhuye_protocol::TurnId::new(),
        workspace: dir.path().to_path_buf(),
        permission_mode: PermissionMode::Plan,
        approval_policy: Some(zhuye_protocol::ApprovalPolicy::Auto),
    };
    let write_decision = agent
        .thread()
        .hook_engine()
        .dispatch(&HookEvent::PreToolUse {
            tool: "write".to_string(),
            args: serde_json::json!({ "path": "a.txt", "content": "x" }),
            ctx: hook_ctx.clone(),
        })
        .await;
    assert!(
        matches!(write_decision, HookDecision::Deny { .. }),
        "PlanModeGate 必须拒绝 write 工具，实际: {write_decision:?}"
    );
    let gate_decision = agent
        .thread()
        .hook_engine()
        .dispatch(&HookEvent::PreToolUse {
            tool: "submit_gate_result".to_string(),
            args: serde_json::json!({ "decision": "pass", "reason": "ok" }),
            ctx: hook_ctx,
        })
        .await;
    assert!(
        matches!(gate_decision, HookDecision::Allow),
        "PlanModeGate 必须放行 submit_gate_result，实际: {gate_decision:?}"
    );
    let _ = agent
        .thread()
        .shutdown_and_wait(Duration::from_secs(3))
        .await;
}

#[tokio::test]
async fn zhuye_native_executes_offline_with_mock_effort_and_session_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(MemoryGateSink::new());
    let (tx, mut rx) = mpsc::channel(64);

    let inv = HarnessInvocation {
        run_id: Uuid::new_v4(),
        node_id: "n_zhuye".to_string(),
        prompt: "请分析当前目录结构".to_string(),
        workspace_dir: dir.path().to_path_buf(),
        scratch_dir: dir.path().join(".scratch"),
        model: Some("mock".to_string()),
        effort: Some("high".to_string()),
        resume_session_id: None,
        extra_args: vec![],
        role: Some(AgentRoleSpec {
            key: "reviewer".to_string(),
            name: "只读审校员".to_string(),
            readonly: true,
            prompt: "仅负责审校，禁止修改文件。".to_string(),
            ..AgentRoleSpec::default()
        }),
        readonly: true,
        skills: vec![SkillSpec {
            key: "audit-skill".to_string(),
            name: "Audit Skill".to_string(),
            content: "Always report evidence.".to_string(),
            files: Default::default(),
        }],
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
        workflow_vars: BTreeMap::from([("branch".to_string(), serde_json::json!("develop"))]),
        env: BTreeMap::new(),
        gate_sink: sink.clone(),
        capability_sink: None,
        subflow_sink: None,
        event_tx: tx,
        cancel: CancellationToken::new(),
    };

    let out = ZhuYeNativeHarness::new().execute(inv).await.unwrap();
    assert!(!out.final_output.is_empty());
    assert!(out.session_id.is_some(), "应返回原生会话 session_id");

    let mut events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        assert!(!ev.event_type.starts_with("zhuye.zhuye."));
        events.push(ev);
    }
    assert!(!events.is_empty());

    // 验证 SubmitGateResultTool 结构化上报链路
    let ctx_agent = Zhuye::builder("mock")
        .workspace(dir.path())
        .build()
        .unwrap();
    let submit_tool = ctx_agent.thread().tools();
    submit_tool.register(Arc::new(SubmitGateResultTool::new(sink.clone())));
    let t = submit_tool.get("submit_gate_result").unwrap();
    let mut tctx = ctx_agent.thread().config().shared_tool_context();
    tctx.timeout = std::time::Duration::from_secs(5);
    tctx.call_id = "c1".to_string();
    t.execute(
        tctx,
        serde_json::json!({
            "decision": "rework",
            "reason": "发现缺少单测",
            "route": ["fix"]
        }),
    )
    .await
    .unwrap();
    let gate = sink.take().unwrap();
    assert_eq!(gate.decision, GateDecision::Rework);
    assert_eq!(gate.route, vec!["fix"]);
    let _ = ctx_agent
        .thread()
        .shutdown_and_wait(Duration::from_secs(3))
        .await;
}

#[tokio::test]
async fn zhuye_builder_accepts_vault_only_env_registry_without_process_keys() {
    let dir = tempfile::tempdir().unwrap();
    let inv_env = BTreeMap::from([(
        "OPENAI_API_KEY".to_string(),
        "sk-vault-only-test-key".to_string(),
    )]);
    let reg = crate::native_endpoints::build_native_registry("openai/gpt-4o", &inv_env).unwrap();
    let agent = Zhuye::builder("openai/gpt-4o")
        .workspace(dir.path())
        .approvals(false)
        .with_model_registry(reg)
        .build()
        .unwrap();
    agent
        .thread()
        .config()
        .set_effort(ReasoningEffortMirror::XHigh);
    assert_eq!(
        agent.thread().config().current_effort(),
        ReasoningEffortMirror::XHigh
    );
    let _ = agent
        .thread()
        .shutdown_and_wait(Duration::from_secs(3))
        .await;
}
