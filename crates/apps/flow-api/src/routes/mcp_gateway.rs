//! 控制面 Streamable HTTP MCP 服务端入口（`POST /mcp` 与 `POST /api/mcp`）。
//!
//! 复刻标准 JSON-RPC 2.0 `initialize` / `tools/list` / `tools/call` 协议，
//! 允许外部 Agent CLI 或自动化系统凭 Personal API Token 直接编排与观测 ZhuYe-Flow。

use axum::Json;
use axum::extract::{Path, Query, State};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::routes::analytics::{AnalyticsQuery, get_analytics};
use crate::routes::approvals::{ListApprovalsQuery, list_approvals};
use crate::routes::assets_extra::preflight_workflow_by_id;
use crate::routes::catalog::ProjectScopeQuery;
use crate::routes::issues::{CreateIssueReq, ListIssuesQuery, create_issue, list_issues};
use crate::routes::repositories::list_repositories;
use crate::routes::run_control::{
    NodeControlReq, RunApprovalReq, WaitRunQuery, approve_run, pass_run_node, reject_run,
    retry_run_node, wait_run,
};
use crate::routes::runs::{
    ListRunsQuery, TriggerRunReq, cancel_run, get_run_detail, list_runs,
    start_workflow_run_internal,
};
use crate::routes::sandboxes::{ListSandboxesQuery, list_sandboxes};
use crate::routes::workflows::{get_workflow, list_workflows};

fn tool_defs() -> Value {
    json!([
        {
            "name": "list_workflows",
            "description": "列出项目与平台工作流模板",
            "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" } } }
        },
        {
            "name": "get_workflow",
            "description": "读取指定工作流完整定义与历史修订",
            "inputSchema": { "type": "object", "required": ["workflow_id"], "properties": { "workflow_id": { "type": "string" } } }
        },
        {
            "name": "preflight_workflow",
            "description": "执行工作流启动前全量预检（角色/技能/规则/MCP/沙盒/仓库/凭据）",
            "inputSchema": { "type": "object", "required": ["workflow_id"], "properties": { "workflow_id": { "type": "string" } } }
        },
        {
            "name": "trigger_run",
            "description": "触发指定工作流 Run（可选传入 inputs、repository_id、base_branch、work_branch）",
            "inputSchema": {
                "type": "object",
                "required": ["workflow_id"],
                "properties": {
                    "workflow_id": { "type": "string" },
                    "inputs": { "type": "object" },
                    "repository_id": { "type": "string" },
                    "base_branch": { "type": "string" },
                    "work_branch": { "type": "string" },
                    "skip_preflight": { "type": "boolean" }
                }
            }
        },
        {
            "name": "list_runs",
            "description": "列出 Run 摘要列表",
            "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" }, "limit": { "type": "integer" } } }
        },
        {
            "name": "get_run",
            "description": "获取单个 Run 详情（节点状态、产物、审批与沙盒）",
            "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" } } }
        },
        {
            "name": "wait_run",
            "description": "长轮询等待 Run 完成或停在审批/暂停（单次最多 25 秒）",
            "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "timeout_secs": { "type": "integer" } } }
        },
        {
            "name": "approve_run",
            "description": "批准当前 Run 等待中的人工审批关口",
            "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "feedback": { "type": "string" } } }
        },
        {
            "name": "reject_run",
            "description": "驳回并打回当前 Run 等待中的人工审批关口",
            "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "feedback": { "type": "string" }, "reject_to": { "type": "string" } } }
        },
        {
            "name": "pass_node",
            "description": "手动放行失败的 Task/Join 节点并推进下游",
            "inputSchema": { "type": "object", "required": ["run_id", "node_id"], "properties": { "run_id": { "type": "string" }, "node_id": { "type": "string" }, "reason": { "type": "string" } } }
        },
        {
            "name": "retry_node",
            "description": "重试指定节点并原地续跑其下游分支",
            "inputSchema": { "type": "object", "required": ["run_id", "node_id"], "properties": { "run_id": { "type": "string" }, "node_id": { "type": "string" }, "feedback": { "type": "string" } } }
        },
        {
            "name": "cancel_run",
            "description": "取消指定 Run",
            "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" } } }
        },
        {
            "name": "list_approvals",
            "description": "列出当前用户可见的人工审批收件箱",
            "inputSchema": { "type": "object", "properties": { "only_pending": { "type": "boolean" } } }
        },
        {
            "name": "list_sandboxes",
            "description": "列出常驻沙盒与即用即销毁沙盒状态",
            "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" }, "mode": { "type": "string" } } }
        },
        {
            "name": "list_repositories",
            "description": "列出项目绑定的 Git 代码仓库",
            "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" } } }
        },
        {
            "name": "list_issues",
            "description": "列出项目下的需求工作项",
            "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" }, "status": { "type": "string" } } }
        },
        {
            "name": "create_issue",
            "description": "在项目中创建需求工作项",
            "inputSchema": {
                "type": "object",
                "required": ["project_id", "title"],
                "properties": {
                    "project_id": { "type": "string" },
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "workflow_id": { "type": "string" },
                    "repository_id": { "type": "string" },
                    "base_branch": { "type": "string" }
                }
            }
        },
        {
            "name": "analytics_summary",
            "description": "获取项目执行成功率、返工率、Token 消耗与成本统计快照",
            "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" }, "days": { "type": "integer" } } }
        }
    ])
}

fn parse_uuid_arg(args: &Value, key: &str) -> Result<Uuid, String> {
    let raw = args
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("缺少必填 UUID 参数 `{key}`"))?;
    Uuid::parse_str(raw.trim()).map_err(|_| format!("参数 `{key}` 不是合法的 UUID: {raw}"))
}

fn opt_uuid_arg(args: &Value, key: &str) -> Result<Option<Uuid>, String> {
    match args.get(key).and_then(|v| v.as_str()).map(str::trim) {
        None | Some("") => Ok(None),
        Some(s) => Uuid::parse_str(s)
            .map(Some)
            .map_err(|_| format!("参数 `{key}` 不是合法 UUID: {s}")),
    }
}

async fn invoke_mcp_tool(
    state: AppState,
    auth: AuthUser,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    match name {
        "list_workflows" => {
            let pid = opt_uuid_arg(&args, "project_id")?;
            let Json(v) = list_workflows(
                State(state),
                auth,
                Query(ProjectScopeQuery { project_id: pid }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "get_workflow" => {
            let id = parse_uuid_arg(&args, "workflow_id")?;
            let Json(v) = get_workflow(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "preflight_workflow" => {
            let id = parse_uuid_arg(&args, "workflow_id")?;
            let Json(v) = preflight_workflow_by_id(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "trigger_run" => {
            let wf_id = parse_uuid_arg(&args, "workflow_id")?;
            let req = TriggerRunReq {
                inputs: args.get("inputs").cloned().unwrap_or_else(|| json!({})),
                skip_preflight: args
                    .get("skip_preflight")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                repository_id: opt_uuid_arg(&args, "repository_id")?,
                base_branch: args
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                work_branch: args
                    .get("work_branch")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                issue_id: opt_uuid_arg(&args, "issue_id")?, sandbox_overrides: None };
            let run = start_workflow_run_internal(&state, &auth, wf_id, req)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!(run))
        }
        "list_runs" => {
            let req = ListRunsQuery {
                project_id: opt_uuid_arg(&args, "project_id")?,
                limit: args.get("limit").and_then(|v| v.as_i64()),
            };
            let Json(v) = list_runs(State(state), auth, Query(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "get_run" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let Json(v) = get_run_detail(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "wait_run" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let q = WaitRunQuery {
                timeout_secs: args.get("timeout_secs").and_then(|v| v.as_u64()),
            };
            let Json(v) = wait_run(State(state), auth, Path(id), Query(q))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "approve_run" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let req = RunApprovalReq {
                decision: Some("approve".to_string()),
                feedback: args
                    .get("feedback")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                reject_to: None,
                node_id: args
                    .get("node_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                values: None,
            };
            let Json(v) = approve_run(State(state), auth, Path(id), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "reject_run" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let req = RunApprovalReq {
                decision: Some("reject".to_string()),
                feedback: args
                    .get("feedback")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                reject_to: args
                    .get("reject_to")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                node_id: args
                    .get("node_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                values: None,
            };
            let Json(v) = reject_run(State(state), auth, Path(id), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "pass_node" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let node_id = args
                .get("node_id")
                .and_then(|v| v.as_str())
                .ok_or("缺少 node_id")?
                .to_string();
            let req = NodeControlReq {
                node_id,
                reason: args
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                feedback: None,
            };
            let Json(v) = pass_run_node(State(state), auth, Path(id), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "retry_node" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let node_id = args
                .get("node_id")
                .and_then(|v| v.as_str())
                .ok_or("缺少 node_id")?
                .to_string();
            let req = NodeControlReq {
                node_id,
                reason: None,
                feedback: args
                    .get("feedback")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
            };
            let Json(v) = retry_run_node(State(state), auth, Path(id), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "cancel_run" => {
            let id = parse_uuid_arg(&args, "run_id")?;
            let Json(v) = cancel_run(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_approvals" => {
            let only_pending = args
                .get("only_pending")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let Json(v) = list_approvals(
                State(state),
                auth,
                Query(ListApprovalsQuery { only_pending }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_sandboxes" => {
            let q = ListSandboxesQuery {
                project_id: opt_uuid_arg(&args, "project_id")?,
                mode: args
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                include_destroyed: false,
                limit: Some(50),
            };
            let Json(v) = list_sandboxes(State(state), auth, Query(q))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_repositories" => {
            let pid = parse_uuid_arg(&args, "project_id")?;
            let Json(v) = list_repositories(State(state), auth, Path(pid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_issues" => {
            let pid = parse_uuid_arg(&args, "project_id")?;
            let q = ListIssuesQuery {
                status: args
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
            };
            let Json(v) = list_issues(State(state), auth, Path(pid), Query(q))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "create_issue" => {
            let pid = parse_uuid_arg(&args, "project_id")?;
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or("缺少 title")?
                .to_string();
            let req = CreateIssueReq {
                title,
                description: args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                priority: args
                    .get("priority")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                workflow_id: opt_uuid_arg(&args, "workflow_id")?,
                repository_id: opt_uuid_arg(&args, "repository_id")?,
                base_branch: args
                    .get("base_branch")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                assignee_id: None,
            };
            let Json(v) = create_issue(State(state), auth, Path(pid), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "analytics_summary" => {
            let q = AnalyticsQuery {
                project_id: opt_uuid_arg(&args, "project_id")?,
                days: args.get("days").and_then(|v| v.as_i64()).map(|n| n as i32),
            };
            let Json(v) = get_analytics(State(state), auth, Query(q))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        other => crate::routes::mcp_tools_ext::invoke_ext_tool(state, auth, other, args).await,
    }
}

/// 处理来自外部客户端的标准 JSON-RPC 2.0 MCP HTTP 请求。
pub async fn handle_mcp_rpc(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<Value>,
) -> Json<Value> {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "zhuye-flow-platform", "version": "0.1.0" }
            }
        })),
        "notifications/initialized" | "ping" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => {
            let mut tools = tool_defs().as_array().cloned().unwrap_or_default();
            tools.extend(crate::routes::mcp_tools_ext::extra_tool_defs());
            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools }
            }))
        }
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match invoke_mcp_tool(state, auth, tool_name, args).await {
                Ok(data) => {
                    let text = serde_json::to_string_pretty(&data).unwrap_or_default();
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": data,
                            "isError": false
                        }
                    }))
                }
                Err(msg) => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": msg }],
                        "isError": true
                    }
                })),
            }
        }
        other => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Unsupported method: {other}") }
        })),
    }
}
