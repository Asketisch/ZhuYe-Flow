//! `inheritance` 模块单元测试：覆盖节点覆写、类型切换、锚点校验与循环继承检测。

use super::*;
use flow_protocol::{NodeKind, WorkflowMetadata, WorkflowTomlDocument};

fn task_node(id: &str, executor: &str) -> NodeSpec {
    NodeSpec {
        id: id.to_string(),
        title: id.to_string(),
        kind: NodeKind::Task {
            executor: executor.to_string(),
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
    }
}

fn base_ir() -> WorkflowIr {
    WorkflowIr {
        schema_version: "v1".to_string(),
        key: "base".to_string(),
        name: "基础流程".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: Default::default(),
        nodes: vec![task_node("step_a", "shell"), task_node("step_b", "shell")],
        edges: vec![],
        finally_nodes: vec![task_node("fin_a", "transform")],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    }
}

#[test]
fn merge_supports_override_kind_switch_replace_and_append_after() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "step_a".to_string(),
        NodeOverridePatch {
            title: Some("准备环境".to_string()),
            kind: Some("agent".to_string()),
            harness: Some("zhuye".to_string()),
            ..Default::default()
        },
    );
    let mut repl_agent = task_node("step_b", "shell");
    repl_agent.kind = NodeKind::Agent {
        role_ref: Some("reviewer".to_string()),
        harness: Some("zhuye".to_string()),
        model: None,
        effort: None,
        node_prompt: None,
        verification: vec![],
        self_loop: None,
        toolhub_tools: vec![],
        capability_policy: None,
        subflow_policy: None,
        runtime_override: Default::default(),
    };
    let delta = WorkflowDeltaSpec {
        key: "child".to_string(),
        extends: "base".to_string(),
        node_overrides: overrides,
        replace_nodes: vec![AnchoredNodeSpec {
            anchor: "step_b".to_string(),
            node: repl_agent,
        }],
        append_after: vec![AnchoredNodeSpec {
            anchor: "step_a".to_string(),
            node: task_node("step_mid", "http"),
        }],
        ..Default::default()
    };

    let merged = merge_workflow_inheritance(&base_ir(), &delta).unwrap();
    let ids: Vec<_> = merged.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["step_a", "step_mid", "step_b"]);
    assert_eq!(merged.nodes[0].title, "准备环境");
    assert!(matches!(
        &merged.nodes[0].kind,
        NodeKind::Agent { harness: Some(h), .. } if h == "zhuye"
    ));
    assert!(matches!(merged.nodes[2].kind, NodeKind::Agent { .. }));
}

#[test]
fn missing_anchor_fails_with_override_error() {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "ghost_node".to_string(),
        NodeOverridePatch {
            title: Some("不存在".to_string()),
            ..Default::default()
        },
    );
    let delta = WorkflowDeltaSpec {
        key: "child".to_string(),
        extends: "base".to_string(),
        node_overrides: overrides,
        ..Default::default()
    };
    let err = merge_workflow_inheritance(&base_ir(), &delta).unwrap_err();
    assert!(matches!(err, InheritanceError::OverrideFailed { .. }));
}

#[test]
fn circular_inheritance_is_rejected() {
    let delta_a = WorkflowDeltaSpec {
        key: "a".to_string(),
        extends: "b".to_string(),
        ..Default::default()
    };
    let delta_b = WorkflowDeltaSpec {
        key: "b".to_string(),
        extends: "a".to_string(),
        ..Default::default()
    };
    let mut loader = |k: &str| match k {
        "b" => Ok(Some(WorkflowTomlDocument::Delta(delta_b.clone()))),
        "a" => Ok(Some(WorkflowTomlDocument::Delta(delta_a.clone()))),
        _ => Ok(None),
    };
    let err = resolve_inheritance_chain("a", &delta_a, &mut loader).unwrap_err();
    assert!(matches!(err, InheritanceError::CircularInheritance(_)));
}
