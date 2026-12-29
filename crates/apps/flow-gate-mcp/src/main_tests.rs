//! `flow-gate-mcp` 门禁、管理决策与 ToolHub 动态能力扩展协议单测。

use std::collections::BTreeMap;

use flow_protocol::{
    CapabilityRequestPayload, GateDecision, GateResult, ManagerDecision, ManagerDecisionAction,
    ToolHubCatalogEntry, ToolRiskLevel, ToolRuntimeKind,
};
use serde_json::json;

use super::handle_jsonrpc_request;

#[test]
fn mcp_submit_gate_manager_decision_get_var_and_toolhub_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("gate_result.json");
    let dec_file = dir.path().join("manager_decision.json");
    let cap_file = dir.path().join("capability_request.json");
    let sf_file = dir.path().join("subflow_request.json");
    let vars = BTreeMap::from([("branch".to_string(), json!("develop"))]);
    let catalog = vec![ToolHubCatalogEntry {
        key: "brief-gen".to_string(),
        name: "发布摘要组装器".to_string(),
        description: "动态组装 Markdown 发布摘要".to_string(),
        version: "1.0.0".to_string(),
        category: "content".to_string(),
        runtime_kind: ToolRuntimeKind::Composite,
        tags: vec!["markdown".to_string()],
        readonly: true,
        risk_level: ToolRiskLevel::Low,
        input_schema: json!({ "type": "object" }),
    }];

    let invalid = handle_jsonrpc_request(
        &json!({ "jsonrpc": "1.0", "id": 0, "method": "ping" }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert_eq!(invalid["error"]["code"], -32600);

    let list = handle_jsonrpc_request(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);

    let search = handle_jsonrpc_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "toolhub_search", "arguments": { "query": "markdown" } }
        }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert!(
        search["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("brief-gen")
    );

    let cap = handle_jsonrpc_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "request_capability_extension",
                "arguments": {
                    "title": "CSV 转 JSON 工具",
                    "problem_statement": "需要将多列异构 CSV 转换为规范 JSON",
                    "desired_tool_key": "csv-to-json",
                    "suggested_runtime": "script",
                    "mode": "wait_and_resume"
                }
            }
        }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert_eq!(cap["result"]["isError"], false);
    let persisted_cap: CapabilityRequestPayload =
        serde_json::from_str(&std::fs::read_to_string(&cap_file).unwrap()).unwrap();
    assert_eq!(
        persisted_cap.desired_tool_key.as_deref(),
        Some("csv-to-json")
    );

    let sf = handle_jsonrpc_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": "invoke_subworkflow",
                "arguments": {
                    "workflow_ref": "builtin-tool-forge",
                    "inputs": { "title": "demo" },
                    "wait_and_resume": true
                }
            }
        }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert_eq!(sf["result"]["isError"], false);
    let persisted_sf: flow_protocol::DynamicSubflowPayload =
        serde_json::from_str(&std::fs::read_to_string(&sf_file).unwrap()).unwrap();
    assert_eq!(persisted_sf.workflow_ref, "builtin-tool-forge");

    let submit = handle_jsonrpc_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "submit_gate_result",
                "arguments": {
                    "decision": "rework",
                    "reason": "单测未过",
                    "jump_to": "implement",
                    "route": ["fix"]
                }
            }
        }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert_eq!(submit["result"]["isError"], false);
    let persisted: GateResult =
        serde_json::from_str(&std::fs::read_to_string(&out_file).unwrap()).unwrap();
    assert_eq!(persisted.decision, GateDecision::Rework);

    let mgr = handle_jsonrpc_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "submit_manager_decision",
                "arguments": {
                    "action": "retry_node",
                    "reason": "重试构建",
                    "guidance": "清理缓存后再跑"
                }
            }
        }),
        &out_file,
        Some(&dec_file),
        Some(&cap_file),
        Some(&sf_file),
        &vars,
        &catalog,
    )
    .unwrap();
    assert_eq!(mgr["result"]["isError"], false);
    let persisted_dec: ManagerDecision =
        serde_json::from_str(&std::fs::read_to_string(&dec_file).unwrap()).unwrap();
    assert_eq!(persisted_dec.action, ManagerDecisionAction::RetryNode);
}
