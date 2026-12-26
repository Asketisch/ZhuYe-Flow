//! ToolHub 静态校验、安全基线扫描、防递归与预算守卫单元测试。

use std::collections::{BTreeMap, BTreeSet};

use flow_domain::{
    CapabilityGuardInput, CapabilityGuardOutcome, evaluate_capability_request_guard,
    resolve_bound_toolhub_specs, validate_tool_key, validate_toolhub_spec,
};
use flow_protocol::{
    AgentRoleSpec, CapabilityExtensionMode, CapabilityExtensionPolicy, CapabilityRequestPayload,
    CompositeToolStep, ScriptLanguage, ToolHubGovernancePolicy, ToolHubSpec, ToolRuntimeKind,
    ToolRuntimeSpec,
};
use serde_json::json;

fn sample_script_spec(code: &str) -> ToolHubSpec {
    ToolHubSpec {
        key: "json-norm".to_string(),
        name: "JSON 规范化器".to_string(),
        description: "规范化并排序 JSON 键".to_string(),
        version: "1.0.0".to_string(),
        category: "data".to_string(),
        tags: vec!["json".to_string(), "util".to_string()],
        status: Default::default(),
        risk_level: Default::default(),
        readonly: true,
        input_schema: json!({ "type": "object", "properties": { "data": { "type": "object" } } }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Script {
            language: ScriptLanguage::Python,
            entrypoint_code: code.to_string(),
            files: BTreeMap::new(),
            timeout_secs: 30,
        },
        test_cases: vec![],
        export_as_mcp: false,
        shared: false,
    }
}

#[test]
fn validates_five_runtime_kinds_and_rejects_security_violations() {
    let ok_spec = sample_script_spec("import sys, json\nprint(json.dumps({'ok': True}))");
    assert!(validate_toolhub_spec(&ok_spec, None).is_ok());

    // 硬编码密钥必须被拒绝
    let leak_spec = sample_script_spec("KEY = 'sk-proj-secret123456'");
    let errs = validate_toolhub_spec(&leak_spec, None).unwrap_err();
    assert!(errs.iter().any(|e| e.contains("硬编码凭据")));

    // 敏感宿主机路径必须被拒绝
    let sock_spec = sample_script_spec("open('/var/run/docker.sock').read()");
    let errs = validate_toolhub_spec(&sock_spec, None).unwrap_err();
    assert!(errs.iter().any(|e| e.contains("敏感路径")));

    // 保留宿主工具名必须被拒绝
    assert!(validate_tool_key("submit_gate_result").is_err());
    assert!(validate_tool_key("request_capability_extension").is_err());

    // Composite 自引用必须被拒绝
    let mut comp = ok_spec.clone();
    comp.key = "brief-gen".to_string();
    comp.runtime = ToolRuntimeSpec::Composite {
        steps: vec![CompositeToolStep {
            id: "s1".to_string(),
            tool_key: "brief-gen".to_string(),
            version: None,
            input_template: json!({}),
        }],
        output_template: "hello {{ input.name }}".to_string(),
    };
    let errs = validate_toolhub_spec(&comp, None).unwrap_err();
    assert!(errs.iter().any(|e| e.contains("自引用")));

    // WASM 校验合法 SHA-256 与治理策略禁用拦截
    let mut wasm_spec = ok_spec;
    wasm_spec.key = "wasm-helper".to_string();
    wasm_spec.runtime = ToolRuntimeSpec::Wasm {
        artifact_uri: "local://tools/helper.wasm".to_string(),
        sha256: "a".repeat(64),
        signature_hex: None,
        config_json: None,
        timeout_secs: 30,
    };
    assert!(validate_toolhub_spec(&wasm_spec, None).is_ok());
    let disallow_wasm = ToolHubGovernancePolicy {
        allow_wasm: false,
        ..Default::default()
    };
    assert!(validate_toolhub_spec(&wasm_spec, Some(&disallow_wasm)).is_err());
}

#[test]
fn capability_guard_enforces_anti_recursion_budget_and_reuse() {
    let policy = CapabilityExtensionPolicy {
        enabled: true,
        default_mode: CapabilityExtensionMode::WaitAndResume,
        max_requests_per_run: 2,
        ..Default::default()
    };
    let gov = ToolHubGovernancePolicy::default();
    let published = BTreeSet::from(["existing-tool".to_string()]);
    let base_req = CapabilityRequestPayload {
        title: "解析 CSV".to_string(),
        problem_statement: "需要把异构 CSV 转换为规范 JSON".to_string(),
        desired_tool_key: Some("csv-to-json".to_string()),
        suggested_runtime: Some(ToolRuntimeKind::Script),
        ..Default::default()
    };

    // 正常放行
    assert_eq!(
        evaluate_capability_request_guard(&CapabilityGuardInput {
            policy: &policy,
            governance: &gov,
            request: &base_req,
            is_forge_run: false,
            existing_requests_in_run: 0,
            published_tool_keys: &published,
        }),
        CapabilityGuardOutcome::AllowForge
    );

    // 造工具流内部禁止递归
    assert!(matches!(
        evaluate_capability_request_guard(&CapabilityGuardInput {
            policy: &policy,
            governance: &gov,
            request: &base_req,
            is_forge_run: true,
            existing_requests_in_run: 0,
            published_tool_keys: &published,
        }),
        CapabilityGuardOutcome::Reject(_)
    ));

    // 超出预算拒绝
    assert!(matches!(
        evaluate_capability_request_guard(&CapabilityGuardInput {
            policy: &policy,
            governance: &gov,
            request: &base_req,
            is_forge_run: false,
            existing_requests_in_run: 2,
            published_tool_keys: &published,
        }),
        CapabilityGuardOutcome::Reject(_)
    ));

    // 命中已有发布工具自动复用
    let mut reuse_req = base_req;
    reuse_req.desired_tool_key = Some("existing-tool".to_string());
    assert_eq!(
        evaluate_capability_request_guard(&CapabilityGuardInput {
            policy: &policy,
            governance: &gov,
            request: &reuse_req,
            is_forge_run: false,
            existing_requests_in_run: 0,
            published_tool_keys: &published,
        }),
        CapabilityGuardOutcome::ReuseExisting {
            tool_key: "existing-tool".to_string()
        }
    );
}

#[test]
fn resolves_role_node_tag_and_dynamic_toolhub_bindings() {
    let t1 = sample_script_spec("print('{}')");
    let mut t2 = sample_script_spec("print('{}')");
    t2.key = "brief-assembler".to_string();
    t2.tags = vec!["content".to_string()];

    let snap = BTreeMap::from([(t1.key.clone(), t1), (t2.key.clone(), t2)]);
    let role = AgentRoleSpec {
        key: "dev".to_string(),
        name: "Dev".to_string(),
        toolhub_tools: vec!["tag:content".to_string()],
        ..Default::default()
    };
    let bound =
        resolve_bound_toolhub_specs(&snap, Some(&role), &[], &["json-norm@1.0.0".to_string()]);
    let keys: Vec<String> = bound.into_iter().map(|s| s.key).collect();
    assert_eq!(keys, vec!["brief-assembler", "json-norm"]);
}
