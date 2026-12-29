#![deny(warnings)]
//! `flow-gate-mcp` —— 外部 Agent CLI 专用轻量 stdio MCP Server。
//!
//! 仅通过本地 JSON 文件与父 Worker 交换门禁裁决（`submit_gate_result`）及只读上下文变量
//! （`workflow_get_var`），绝不反向连接 `flow-api` 或持有数据库凭据。

mod subflow_mcp;
mod toolhub_mcp;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use clap::Parser;
use flow_protocol::{
    GateDecision, GateFinding, GateResult, InputFieldSpec, ManagerDecision, ToolHubCatalogEntry,
};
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
    #[arg(long)]
    capability_request_file: Option<PathBuf>,
    #[arg(long)]
    subflow_request_file: Option<PathBuf>,
    #[arg(long)]
    toolhub_catalog_file: Option<PathBuf>,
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

/// 若模型声明 `fail` 但理由为空或明显矛盾，要求其在当前回合核对步骤回执后再提交。
fn validate_fail_reason_not_contradictory(gate: &GateResult) -> Result<(), String> {
    if gate.decision != GateDecision::Fail {
        return Ok(());
    }
    let reason = gate.reason.trim();
    if reason.is_empty() {
        return Err("check-your-reason: decision=fail 必须填写具体失败原因".to_string());
    }
    let lower = reason.to_ascii_lowercase();
    let looks_success = matches!(
        lower.as_str(),
        "ok" | "pass" | "passed" | "success" | "succeeded" | "all passed" | "no issues"
    ) || matches!(reason, "通过" | "全部通过" | "已完成" | "无问题");
    if looks_success {
        return Err(
            "check-your-reason: 你提交了 decision=fail，但 reason 显示任务已通过；请核对真实工具输出后再决定 pass 或补充具体失败证据".to_string(),
        );
    }
    Ok(())
}

fn tools_list_payload(
    include_manager_tool: bool,
    has_catalog: bool,
    has_capability_file: bool,
    has_subflow_file: bool,
) -> Value {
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
            "description": "提交工作流管理 Agent 的最终结构化决策（action: retry_node / jump_to / pass_node / ask_human / fail_run / complete / trigger_workflow / request_tool_forge）。",
            "inputSchema": {
                "type": "object",
                "required": ["action", "reason"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["retry_node", "jump_to", "pass_node", "ask_human", "fail_run", "complete", "trigger_workflow", "request_tool_forge"]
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
                    "wait_and_resume": { "type": "boolean" },
                    "next_steps": { "type": "array", "items": { "type": "string" } },
                    "capability_request": { "type": "object" }
                }
            }
        }));
    }
    toolhub_mcp::append_toolhub_tool_defs(&mut tools, has_catalog, has_capability_file);
    subflow_mcp::append_subflow_tool_def(&mut tools, has_subflow_file);
    json!({ "tools": tools })
}

fn handle_jsonrpc_request(
    req: &Value,
    output_file: &Path,
    manager_decision_file: Option<&Path>,
    capability_request_file: Option<&Path>,
    subflow_request_file: Option<&Path>,
    vars: &BTreeMap<String, Value>,
    toolhub_catalog: &[ToolHubCatalogEntry],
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
        "tools/list" => Ok(tools_list_payload(
            manager_decision_file.is_some(),
            !toolhub_catalog.is_empty(),
            capability_request_file.is_some(),
            subflow_request_file.is_some(),
        )),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match name {
                "submit_gate_result" => match parse_gate_args(&args).and_then(|g| {
                    validate_fail_reason_not_contradictory(&g)?;
                    write_json_atomic(output_file, &g).map(|()| g)
                }) {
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
                "toolhub_search" => Ok(toolhub_mcp::handle_toolhub_search(toolhub_catalog, &args)),
                "request_capability_extension" => {
                    let Some(cap_file) = capability_request_file else {
                        return Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "当前节点未启用动态能力扩展通道" }
                        }));
                    };
                    match toolhub_mcp::parse_capability_request(args)
                        .and_then(|r| write_json_atomic(cap_file, &r).map(|()| r))
                    {
                        Ok(req) => Ok(json!({
                            "content": [{ "type": "text", "text": serde_json::to_string(&req).unwrap_or_default() }],
                            "isError": false
                        })),
                        Err(err) => Ok(json!({
                            "content": [{ "type": "text", "text": err }],
                            "isError": true
                        })),
                    }
                }
                "invoke_subworkflow" => {
                    let Some(sf_file) = subflow_request_file else {
                        return Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "当前节点未启用动态子工作流调用通道" }
                        }));
                    };
                    match subflow_mcp::parse_subflow_request(args)
                        .and_then(|r| write_json_atomic(sf_file, &r).map(|()| r))
                    {
                        Ok(req) => Ok(json!({
                            "content": [{ "type": "text", "text": serde_json::to_string(&req).unwrap_or_default() }],
                            "isError": false
                        })),
                        Err(err) => Ok(json!({
                            "content": [{ "type": "text", "text": err }],
                            "isError": true
                        })),
                    }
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
    let toolhub_catalog = toolhub_mcp::load_toolhub_catalog(args.toolhub_catalog_file.as_deref());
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
            args.capability_request_file.as_deref(),
            args.subflow_request_file.as_deref(),
            &vars,
            &toolhub_catalog,
        ) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
