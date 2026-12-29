//! 管理 Agent 配置校验、提示词组装、日志截断与决策解析单元测试。

use std::collections::BTreeMap;

use chrono::Utc;
use flow_domain::{
    MANAGER_CACHE_LOCAL_REL_PATH, ManagerPromptInput, format_manager_prompt,
    parse_manager_decision, truncate_log_head_tail, validate_manager_decision,
    validate_manager_spec,
};
use flow_protocol::{
    ManagerDecision, ManagerDecisionAction, ManagerTrigger, NodeExecutionPolicy, NodeKind,
    NodeReportEntry, NodeReportStatus, NodeSpec, WorkflowIr, WorkflowManagerSpec, WorkflowMetadata,
    WorkspaceJumpPolicy,
};

fn test_ir(manager: Option<WorkflowManagerSpec>) -> WorkflowIr {
    let mk = |id: &str| NodeSpec {
        id: id.to_string(),
        title: id.to_string(),
        kind: NodeKind::Task {
            executor: "shell".to_string(),
        },
        enabled: true,
        config: BTreeMap::new(),
        inject_variables: BTreeMap::new(),
        skip_condition: None,
        artifact_outputs: vec![],
        join_rule: Default::default(),
        policy: NodeExecutionPolicy::default(),
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    };
    WorkflowIr {
        schema_version: "v1".to_string(),
        key: "mgr-test".to_string(),
        name: "mgr-test".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: Default::default(),
        nodes: vec![mk("a"), mk("b"), mk("c")],
        edges: vec![],
        finally_nodes: vec![],
        manager,
        capability_policy: None,
        subflow_policy: None,
    }
}

#[test]
fn truncate_handles_multibyte_utf8_safely() {
    let text = "中文日志输出🧪".repeat(100);
    let out = truncate_log_head_tail(&text, 120);
    assert!(out.contains("已省略"));
    assert!(out.chars().count() <= 130);
}

#[test]
fn invalid_manager_policies_are_rejected() {
    let ir = test_ir(Some(WorkflowManagerSpec {
        enabled: true,
        on_exhausted: "unknown".to_string(),
        ..Default::default()
    }));
    assert!(validate_manager_spec(&ir).is_err());

    let ir2 = test_ir(Some(WorkflowManagerSpec {
        enabled: true,
        timeout_secs: Some(0),
        ..Default::default()
    }));
    assert!(validate_manager_spec(&ir2).is_err());
}

#[test]
fn parse_and_validate_manager_decisions() {
    let raw = "分析完成，建议回跳：\n```json\n{\"action\":\"jump_to\",\"target_node_id\":\"a\",\"reason\":\"需要补齐输入\",\"workspace_policy\":\"keep\"}\n```";
    let dec = parse_manager_decision(raw).unwrap();
    assert_eq!(dec.action, ManagerDecisionAction::JumpTo);
    assert_eq!(dec.workspace_policy, WorkspaceJumpPolicy::Keep);

    let ir = test_ir(Some(WorkflowManagerSpec {
        enabled: true,
        allowed_next_workflows: vec!["deploy-prod".to_string()],
        ..Default::default()
    }));
    let spec = ir.manager.as_ref().unwrap();
    assert!(
        validate_manager_decision(&ir, spec, ManagerTrigger::NodeFailed, Some("b"), &dec).is_ok()
    );

    // 禁止从 b 跳到下游 c
    let bad_jump = ManagerDecision {
        target_node_id: Some("c".to_string()),
        ..dec
    };
    assert!(
        validate_manager_decision(&ir, spec, ManagerTrigger::NodeFailed, Some("b"), &bad_jump)
            .is_err()
    );

    // 终态白名单校验与返工开关
    let trig_bad = ManagerDecision {
        action: ManagerDecisionAction::TriggerWorkflow,
        reason: "ok".to_string(),
        summary: None,
        target_node_id: None,
        guidance: None,
        variables_patch: BTreeMap::new(),
        route: vec![],
        workspace_policy: WorkspaceJumpPolicy::Keep,
        action_required: None,
        input_schema: vec![],
        next_workflow_key: Some("other-wf".to_string()),
        next_workflow_inputs: BTreeMap::new(),
        wait_and_resume: false,
        next_steps: vec![],
        capability_request: None,
    };
    assert!(
        validate_manager_decision(
            &ir,
            spec,
            ManagerTrigger::WorkflowCompleted,
            None,
            &trig_bad
        )
        .is_err()
    );

    let trig_ok = ManagerDecision {
        next_workflow_key: Some("deploy-prod".to_string()),
        ..trig_bad
    };
    assert!(
        validate_manager_decision(&ir, spec, ManagerTrigger::WorkflowCompleted, None, &trig_ok)
            .is_ok()
    );
}

#[test]
fn prompt_includes_index_and_respects_budget() {
    let ir = test_ir(Some(WorkflowManagerSpec {
        enabled: true,
        max_inline_cache_chars: 600,
        ..Default::default()
    }));
    let entries: Vec<NodeReportEntry> = (1..=4)
        .map(|i| NodeReportEntry {
            seq: i,
            node_id: format!("n{i}"),
            title: format!("步骤{i}"),
            kind: "task:shell".to_string(),
            attempt: 1,
            rework_count: 0,
            status: NodeReportStatus::Ok,
            node_status: "succeeded".to_string(),
            handled_by: None,
            duration_ms: 100,
            summary: format!("第 {i} 步成功"),
            outputs_digest: BTreeMap::new(),
            artifacts: vec![],
            log_excerpt: "LOG_LINE ".repeat(60),
            error: None,
            recorded_at: Utc::now(),
        })
        .collect();
    let prompt = format_manager_prompt(ManagerPromptInput {
        ir: &ir,
        spec: ir.manager.as_ref().unwrap(),
        trigger: ManagerTrigger::WorkflowCompleted,
        round: 1,
        used_interventions: 0,
        custom_prompt: Some("检查交付完整性"),
        cached_reports: &entries,
        failed_node_id: None,
        failed_error: None,
        failed_findings_json: None,
        run_stats_json: Some("{\"cost_usd\":0.01}"),
    });
    assert!(prompt.contains("n1"));
    assert!(prompt.contains("n4"));
    assert!(prompt.contains("未内联"));
    assert!(prompt.contains(MANAGER_CACHE_LOCAL_REL_PATH));
}

#[test]
fn toml_roundtrip_preserves_manager_spec() {
    let ir = test_ir(Some(WorkflowManagerSpec {
        enabled: true,
        role_ref: Some("lead".to_string()),
        harness: Some("mock".to_string()),
        model: Some("mock".to_string()),
        allow_completion_rework: true,
        max_interventions: 5,
        allowed_next_workflows: vec!["release".to_string()],
        ..Default::default()
    }));
    let toml_src = flow_domain::to_toml_pretty(&ir).unwrap();
    let reparsed = flow_domain::parse_and_validate_toml(&toml_src).unwrap();
    assert_eq!(reparsed.manager, ir.manager);
}
