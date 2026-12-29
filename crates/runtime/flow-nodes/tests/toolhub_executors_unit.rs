//! L3 ToolHub 多形态运行时（Script / HTTP / Composite / WASM）与 `toolhub_verify` 确定性测试。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;
use flow_harness::HarnessRegistry;
use flow_nodes::{ActiveSandbox, NodeRegistry, NodeRunContext};
use flow_protocol::{
    CompositeToolStep, GateDecision, NodeExecutionPolicy, NodeKind, NodeSpec, SandboxSpec,
    ScriptLanguage, ToolHubSpec, ToolRuntimeSpec, ToolTestCase, WorkflowIr, WorkflowMetadata,
    WorkflowSnapshot,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn make_ctx(
    ws: PathBuf,
    scratch: PathBuf,
    rendered_config: serde_json::Value,
    tools: BTreeMap<String, ToolHubSpec>,
) -> NodeRunContext {
    let (tx, _rx) = mpsc::channel(32);
    let sandbox = ActiveSandbox::from_spec(&SandboxSpec::default(), &ws);
    NodeRunContext {
        run_id: Uuid::new_v4(),
        attempt: 1,
        rendered_config,
        workflow_vars: BTreeMap::new(),
        env: BTreeMap::new(),
        snapshot: WorkflowSnapshot {
            workflow: WorkflowIr {
                schema_version: "v1".to_string(),
                key: "toolhub-test".to_string(),
                name: "ToolHub Test".to_string(),
                description: String::new(),
                extends: None,
                metadata: WorkflowMetadata::default(),
                requirements: vec![],
                defaults: BTreeMap::new(),
                sandbox: SandboxSpec::default(),
                nodes: vec![],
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
            toolhub_tools: tools,
            runtime_profiles: Default::default(),
            sandbox_profiles: Default::default(),
            frozen_at: Utc::now(),
        },
        workspace_dir: ws,
        scratch_dir: scratch,
        artifact_root_dir: None,
        sandbox,
        harnesses: Arc::new(HarnessRegistry::with_defaults()),
        event_tx: tx,
        cancel: CancellationToken::new(),
    }
}

fn task_node(id: &str, executor: &str, reject_to: Option<&str>) -> NodeSpec {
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
        policy: NodeExecutionPolicy {
            reject_to: reject_to.map(ToString::to_string),
            ..Default::default()
        },
        ui: None,
        interaction: Default::default(),
        sandbox: None,
    }
}

#[tokio::test]
async fn script_and_composite_dynamic_assembler_execute_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let sc = dir.path().join("sc");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&sc).unwrap();

    let py_tool = ToolHubSpec {
        key: "word-stats".to_string(),
        name: "词频统计脚本".to_string(),
        description: "统计输入文本词数并转大写标题".to_string(),
        version: "1.0.0".to_string(),
        category: "data".to_string(),
        tags: vec!["text".to_string()],
        status: Default::default(),
        risk_level: Default::default(),
        readonly: true,
        input_schema: json!({ "type": "object", "properties": { "text": { "type": "string" } } }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Script {
            language: ScriptLanguage::Python,
            entrypoint_code: "import sys, json\nd = json.load(sys.stdin)\nt = d.get('text','')\nprint(json.dumps({'words': len(t.split()), 'upper': t.upper()}))".to_string(),
            files: BTreeMap::new(),
            timeout_secs: 15,
        },
        test_cases: vec![],
        export_as_mcp: false,
        shared: false,
    };

    let comp_tool = ToolHubSpec {
        key: "brief-assembler".to_string(),
        name: "动态摘要组装器".to_string(),
        description: "调用统计工具并动态拼装 Markdown 摘要".to_string(),
        version: "1.0.0".to_string(),
        category: "content".to_string(),
        tags: vec!["markdown".to_string()],
        status: Default::default(),
        risk_level: Default::default(),
        readonly: true,
        input_schema: json!({ "type": "object", "properties": { "title": { "type": "string" }, "body": { "type": "string" } } }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Composite {
            steps: vec![CompositeToolStep {
                id: "stats".to_string(),
                tool_key: "word-stats".to_string(),
                version: None,
                input_template: json!({ "text": "{{ input.body }}" }),
            }],
            output_template: "# {{ input.title }}\nWords: {{ steps.stats.words }}\nUpper: {{ steps.stats.upper }}".to_string(),
        },
        test_cases: vec![],
        export_as_mcp: false,
        shared: false,
    };

    let tools = BTreeMap::from([
        (py_tool.key.clone(), py_tool),
        (comp_tool.key.clone(), comp_tool),
    ]);
    let reg = NodeRegistry::with_defaults();
    let exec = reg.get("toolhub").unwrap();
    let out = exec
        .execute(
            &task_node("assemble", "toolhub", None),
            make_ctx(
                ws,
                sc,
                json!({
                    "tool_key": "brief-assembler",
                    "input": { "title": "Release v1", "body": "hello toolhub world" }
                }),
                tools,
            ),
        )
        .await
        .unwrap();

    assert_eq!(out.outputs["ok"], json!(true));
    let txt = out.outputs["output_text"].as_str().unwrap();
    assert!(txt.contains("# Release v1"));
    assert!(txt.contains("Words: 3"));
    assert!(txt.contains("Upper: HELLO TOOLHUB WORLD"));
}

#[tokio::test]
async fn toolhub_verify_passes_valid_tool_and_reworks_failing_cases() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let sc = dir.path().join("sc");
    std::fs::create_dir_all(ws.join(".toolhub-build/adder")).unwrap();
    std::fs::create_dir_all(&sc).unwrap();

    let mut spec = ToolHubSpec {
        key: "adder".to_string(),
        name: "确定性加法工具".to_string(),
        description: "对输入 a+b 求和".to_string(),
        version: "1.0.0".to_string(),
        category: "math".to_string(),
        tags: vec!["math".to_string()],
        status: Default::default(),
        risk_level: Default::default(),
        readonly: true,
        input_schema: json!({ "type": "object" }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Script {
            language: ScriptLanguage::Python,
            entrypoint_code: "import sys, json\nd=json.load(sys.stdin)\nprint(json.dumps({'sum': d['a'] + d['b']}))".to_string(),
            files: BTreeMap::new(),
            timeout_secs: 15,
        },
        test_cases: vec![ToolTestCase {
            name: "basic_add".to_string(),
            input: json!({ "a": 2, "b": 3 }),
            expect_ok: true,
            expect_json_subset: Some(json!({ "sum": 5 })),
            expect_text_contains: vec![],
        }],
        export_as_mcp: false,
        shared: false,
    };

    let manifest_path = ws.join(".toolhub-build/adder/tool.toml");
    std::fs::write(&manifest_path, toml::to_string_pretty(&spec).unwrap()).unwrap();

    let reg = NodeRegistry::with_defaults();
    let verifier = reg.get("toolhub_verify").unwrap();
    let pass_out = verifier
        .execute(
            &task_node("verify", "toolhub_verify", Some("implement")),
            make_ctx(
                ws.clone(),
                sc.clone(),
                json!({ "manifest_path": ".toolhub-build/adder/tool.toml" }),
                BTreeMap::new(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(pass_out.gate_result.unwrap().decision, GateDecision::Pass);
    assert!(ws.join("artifacts/tool_test_report.json").is_file());

    // 破坏预期触发自动 Rework
    spec.test_cases[0].expect_json_subset = Some(json!({ "sum": 999 }));
    std::fs::write(&manifest_path, toml::to_string_pretty(&spec).unwrap()).unwrap();
    let fail_out = verifier
        .execute(
            &task_node("verify", "toolhub_verify", Some("implement")),
            make_ctx(
                ws,
                sc,
                json!({ "manifest_path": ".toolhub-build/adder/tool.toml" }),
                BTreeMap::new(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(fail_out.gate_result.unwrap().decision, GateDecision::Rework);
}

#[tokio::test]
async fn wasm_toolhub_executes_real_component_and_rejects_bad_sha256() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../zhuye-agent/tests/fixtures/plugins/plugin-demo/bin/zhuye-demo-tool.wasm");
    assert!(
        fixture.is_file(),
        "缺少只读子模块 WASM fixture: {}",
        fixture.display()
    );
    let bytes = std::fs::read(&fixture).unwrap();
    let mut h = Sha256::new();
    h.update(&bytes);
    let sha256: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let sc = dir.path().join("sc");
    std::fs::create_dir_all(ws.join("wasm")).unwrap();
    std::fs::create_dir_all(&sc).unwrap();
    std::fs::write(ws.join("wasm/demo.wasm"), &bytes).unwrap();

    let wasm_tool = ToolHubSpec {
        key: "demo-wasm".to_string(),
        name: "WASM 组件工具样例".to_string(),
        description: "通过 zhuye_wasm 进程内执行的真实 WASM 组件".to_string(),
        version: "1.0.0".to_string(),
        category: "wasm".to_string(),
        tags: vec!["wasm".to_string()],
        status: Default::default(),
        risk_level: Default::default(),
        readonly: true,
        input_schema: json!({ "type": "object", "properties": { "text": { "type": "string" } } }),
        output_schema: None,
        required_secrets: vec![],
        allowed_domains: vec![],
        runtime: ToolRuntimeSpec::Wasm {
            artifact_uri: "wasm/demo.wasm".to_string(),
            sha256: sha256.clone(),
            signature_hex: None,
            config_json: None,
            timeout_secs: 30,
        },
        test_cases: vec![],
        export_as_mcp: false,
        shared: false,
    };

    let reg = NodeRegistry::with_defaults();
    let exec = reg.get("toolhub").unwrap();
    let ok_out = exec
        .execute(
            &task_node("run_wasm", "toolhub", None),
            make_ctx(
                ws.clone(),
                sc.clone(),
                json!({ "tool_key": "demo-wasm", "input": { "text": "zhuye-flow" } }),
                BTreeMap::from([(wasm_tool.key.clone(), wasm_tool.clone())]),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        ok_out.outputs["ok"],
        json!(true),
        "WASM 输出: {:?}",
        ok_out.outputs
    );

    // 篡改期望 SHA-256 必须 fail-closed 拦截
    let mut bad_wasm = wasm_tool;
    if let ToolRuntimeSpec::Wasm { sha256, .. } = &mut bad_wasm.runtime {
        *sha256 = "0".repeat(64);
    }
    let bad_out = exec
        .execute(
            &task_node("run_bad_wasm", "toolhub", None),
            make_ctx(
                ws,
                sc,
                json!({ "tool_key": "demo-wasm", "input": { "text": "x" } }),
                BTreeMap::from([(bad_wasm.key.clone(), bad_wasm)]),
            ),
        )
        .await
        .unwrap();
    assert_eq!(bad_out.outputs["ok"], json!(false));
    assert!(
        bad_out
            .gate_result
            .unwrap()
            .reason
            .contains("SHA-256 校验失败")
    );
}
