#![deny(warnings)]
//! `flow-gate-mcp` —— 外部 Agent CLI 专用轻量 stdio MCP Server。
//!
//! 仅通过本地 JSON 文件与父 Worker 交换门禁裁决（`submit_gate_result`）及只读上下文变量
//! （`workflow_get_var`），绝不反向连接 `flow-api` 或持有数据库凭据。

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use clap::Parser;
use flow_protocol::{GateDecision, GateFinding, GateResult, InputFieldSpec, ManagerDecision};
use serde::Serialize;
use serde_json::{Value, json};

static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Parser)]
#[command(name = "flow-gate-mcp")]
struct Args {
    #[arg(long)]
    output_file: PathBuf,
    #[arg(long)]
    vars_file: Option<PathBuf>,
    #[arg(long)]
    manager_decision_file: Option<PathBuf>,
}

fn load_vars(path: Option<&Path>) -> BTreeMap<String, Value> {
    let Some(p) = path else {
        return BTreeMap::new();
    };
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 唯一临时文件名 + `sync_all()` + 原子 `rename`，避免并发写互相覆盖或掉电半写。
fn write_json_atomic<T: Serialize>(output_file: &Path, payload: &T) -> Result<(), String> {
    if let Some(parent) = output_file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = output_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output.json");
    let tmp = output_file.with_file_name(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let body = serde_json::to_vec_pretty(payload).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(&body).and_then(|()| file.sync_all()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, output_file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

fn parse_gate_args(args: &Value) -> Result<GateResult, String> {
    let decision = match args.get("decision").and_then(|v| v.as_str()) {
        Some("pass") => GateDecision::Pass,
        Some("rework") => GateDecision::Rework,
        Some("fail") => GateDecision::Fail,
        Some("human") => GateDecision::Human,
        other => return Err(format!("不支持的 decision: {other:?}")),
    };
    let reason = args
        .get("reason")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "缺少必填字段 reason".to_string())?
        .to_string();
    let action_required = args
        .get("action_required")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let summary = args
        .get("summary")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let jump_to = args
        .get("jump_to")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let findings: Vec<GateFinding> = args
        .get("findings")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let route: Vec<String> = args
        .get("route")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let input_schema: Vec<InputFieldSpec> = args
        .get("input_schema")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();

    Ok(GateResult {
        decision,
        reason,
        action_required,
        summary,
        jump_to,
        findings,
        route,
        input_schema,
    })
}

fn tools_list_payload(include_manager_tool: bool) -> Value {
    let mut tools = vec![
        json!({
            "name": "submit_gate_result",
            "description": "提交工作流节点最终门禁裁决（pass / rework / fail / human）、动态跳转与条件路由标签。",
            "inputSchema": {
                "type": "object",
                "required": ["decision", "reason"],
                "properties": {
                    "decision": { "type": "string", "enum": ["pass", "rework", "fail", "human"] },
                    "reason": { "type": "string" },
                    "action_required": { "type": "string" },
                    "summary": { "type": "string" },
                    "jump_to": { "type": "string" },
                    "findings": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["title"],
                            "properties": {
                                "severity": { "type": "string" },
                                "title": { "type": "string" },
                                "evidence": { "type": "string" }
                            }
                        }
                    },
                    "route": { "type": "array", "items": { "type": "string" } },
                    "input_schema": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["name"],
                            "properties": {
                                "name": { "type": "string" },
                                "label": { "type": "string" },
                                "field_type": { "type": "string" },
                                "required": { "type": "boolean" },
                                "description": { "type": "string" },
                                "options": { "type": "array", "items": { "type": "string" } }
                            }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "workflow_get_var",
            "description": "读取当前工作流上下文已脱敏变量或上游节点产出。",
            "inputSchema": {
                "type": "object",
                "properties": { "key": { "type": "string" } }
            }
        }),
    ];
    if include_manager_tool {
        tools.push(json!({
            "name": "submit_manager_decision",
            "description": "提交工作流管理 Agent 的最终结构化决策（action: retry_node / jump_to / pass_node / ask_human / fail_run / complete / trigger_workflow）。",
            "inputSchema": {
                "type": "object",
                "required": ["action", "reason"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["retry_node", "jump_to", "pass_node", "ask_human", "fail_run", "complete", "trigger_workflow"]
                    },
                    "reason": { "type": "string" },
                    "summary": { "type": "string" },
                    "target_node_id": { "type": "string" },
                    "guidance": { "type": "string" },
                    "variables_patch": { "type": "object" },
                    "route": { "type": "array", "items": { "type": "string" } },
                    "workspace_policy": { "type": "string", "enum": ["keep", "rollback_git"] },
                    "action_required": { "type": "string" },
                    "input_schema": { "type": "array", "items": { "type": "object" } },
                    "next_workflow_key": { "type": "string" },
                    "next_workflow_inputs": { "type": "object" },
                    "next_steps": { "type": "array", "items": { "type": "string" } }
                }
            }
        }));
    }
    json!({ "tools": tools })
}

fn handle_jsonrpc_request(
    req: &Value,
    output_file: &Path,
    manager_decision_file: Option<&Path>,
    vars: &BTreeMap<String, Value>,
) -> Option<Value> {
    let id = req.get("id").cloned()?;
    if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32600, "message": "Invalid Request: jsonrpc must be \"2.0\"" }
        }));
    }
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "flow-gate-mcp", "version": "0.1.0" }
        })),
        "tools/list" => Ok(tools_list_payload(manager_decision_file.is_some())),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match name {
                "submit_gate_result" => match parse_gate_args(&args)
                    .and_then(|g| write_json_atomic(output_file, &g).map(|()| g))
                {
                    Ok(gate) => Ok(json!({
                        "content": [{ "type": "text", "text": serde_json::to_string(&gate).unwrap_or_default() }],
                        "isError": false
                    })),
                    Err(err) => Ok(json!({
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    })),
                },
                "submit_manager_decision" => {
                    let Some(dec_file) = manager_decision_file else {
                        return Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "当前节点未启用管理决策输出路径" }
                        }));
                    };
                    let res = serde_json::from_value::<ManagerDecision>(args)
                        .map_err(|e| format!("ManagerDecision 参数校验失败: {e}"))
                        .and_then(|d| write_json_atomic(dec_file, &d).map(|()| d));
                    match res {
                        Ok(dec) => Ok(json!({
                            "content": [{ "type": "text", "text": format!("已记录管理决策: {}", dec.action.as_str()) }],
                            "isError": false
                        })),
                        Err(err) => Ok(json!({
                            "content": [{ "type": "text", "text": err }],
                            "isError": true
                        })),
                    }
                }
                "workflow_get_var" => {
                    let text = if let Some(key) = args.get("key").and_then(|v| v.as_str()) {
                        let v = vars.get(key).cloned().unwrap_or(Value::Null);
                        serde_json::to_string_pretty(&v).unwrap_or_else(|_| "null".to_string())
                    } else {
                        let keys: Vec<&String> = vars.keys().collect();
                        serde_json::to_string_pretty(&keys).unwrap_or_else(|_| "[]".to_string())
                    };
                    Ok(json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }))
                }
                other => Err((-32601, format!("未知工具: {other}"))),
            }
        }
        "ping" => Ok(json!({})),
        other => Err((-32601, format!("未知方法: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let vars = load_vars(args.vars_file.as_deref());
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            writeln!(stdout, "{err}")?;
            stdout.flush()?;
            continue;
        };
        if let Some(resp) = handle_jsonrpc_request(
            &req,
            &args.output_file,
            args.manager_decision_file.as_deref(),
            &vars,
        ) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::ManagerDecisionAction;

    #[test]
    fn mcp_submit_gate_manager_decision_and_get_var_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let out_file = dir.path().join("gate_result.json");
        let dec_file = dir.path().join("manager_decision.json");
        let vars = BTreeMap::from([("branch".to_string(), json!("develop"))]);

        let invalid = handle_jsonrpc_request(
            &json!({ "jsonrpc": "1.0", "id": 0, "method": "ping" }),
            &out_file,
            Some(&dec_file),
            &vars,
        )
        .unwrap();
        assert_eq!(invalid["error"]["code"], -32600);

        let list = handle_jsonrpc_request(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            &out_file,
            Some(&dec_file),
            &vars,
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 3);
        assert!(tools[0]["inputSchema"]["properties"]["findings"]["items"].is_object());
        assert!(tools[0]["inputSchema"]["properties"]["input_schema"]["items"].is_object());

        let get_var = handle_jsonrpc_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "workflow_get_var", "arguments": { "key": "branch" } }
            }),
            &out_file,
            Some(&dec_file),
            &vars,
        )
        .unwrap();
        assert!(
            get_var["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("develop")
        );

        let submit = handle_jsonrpc_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "submit_gate_result",
                    "arguments": {
                        "decision": "rework",
                        "reason": "单测未过",
                        "jump_to": "implement",
                        "route": ["fix"],
                        "input_schema": [{"name": "note", "label": "备注"}]
                    }
                }
            }),
            &out_file,
            Some(&dec_file),
            &vars,
        )
        .unwrap();
        assert_eq!(submit["result"]["isError"], false);

        let persisted: GateResult =
            serde_json::from_str(&std::fs::read_to_string(&out_file).unwrap()).unwrap();
        assert_eq!(persisted.decision, GateDecision::Rework);
        assert_eq!(persisted.jump_to.as_deref(), Some("implement"));

        let mgr = handle_jsonrpc_request(
            &json!({
                "jsonrpc": "2.0",
                "id": 4,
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
            &vars,
        )
        .unwrap();
        assert_eq!(mgr["result"]["isError"], false);

        let persisted_dec: ManagerDecision =
            serde_json::from_str(&std::fs::read_to_string(&dec_file).unwrap()).unwrap();
        assert_eq!(persisted_dec.action, ManagerDecisionAction::RetryNode);
        assert_eq!(persisted_dec.guidance.as_deref(), Some("清理缓存后再跑"));
    }
}
