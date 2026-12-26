#![deny(warnings)]
//! 扩展控制面 MCP 工具集与 `/api/v1/capabilities` 全量操作发现目录。

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::routes::{
    assistant, bots_rooms, capability_requests, eval_evolution, governance, knowledge_markets,
    previews_issues, run_interactions, runners, runs, schedules_ext, toolhub,
};

/// 附加到 MCP `tools/list` 的扩展工具定义数组。
pub fn extra_tool_defs() -> Vec<Value> {
    vec![
        json!({ "name": "assistant_chat", "description": "向 AI 对话工作台发送指令并支持 @ 引用与触发工作流", "inputSchema": { "type": "object", "required": ["message"], "properties": { "message": { "type": "string" }, "session_id": { "type": "string" }, "project_id": { "type": "string" } } } }),
        json!({ "name": "list_assistant_sessions", "description": "列出当前用户 AI 对话工作台会话", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "search_knowledge", "description": "检索团队已连接的知识库上下文（WeKnora/Obsidian/Notion/飞书/思源）", "inputSchema": { "type": "object", "required": ["query"], "properties": { "query": { "type": "string" }, "project_id": { "type": "string" } } } }),
        json!({ "name": "list_knowledge_connectors", "description": "列出可用知识库连接器", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "list_mcp_market", "description": "浏览官方内置 MCP 工具市场", "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } } } }),
        json!({ "name": "install_mcp_market", "description": "一键安装 MCP 市场工具到指定项目", "inputSchema": { "type": "object", "required": ["slug"], "properties": { "slug": { "type": "string" }, "project_id": { "type": "string" } } } }),
        json!({ "name": "list_skillhub", "description": "浏览 SkillHub 精选工程技能商店", "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } } } }),
        json!({ "name": "install_skillhub", "description": "一键安装 SkillHub 技能到指定项目", "inputSchema": { "type": "object", "required": ["slug"], "properties": { "slug": { "type": "string" }, "project_id": { "type": "string" } } } }),
        json!({ "name": "list_toolhub", "description": "浏览内置 ToolHub 可复用工具（支持按关键词、运行时与发布态筛选）", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" }, "q": { "type": "string" }, "runtime_kind": { "type": "string" }, "published_only": { "type": "boolean" } } } }),
        json!({ "name": "get_toolhub_tool", "description": "获取指定 ToolHub 工具的完整规格与历史版本快照", "inputSchema": { "type": "object", "required": ["tool_id"], "properties": { "tool_id": { "type": "string" } } } }),
        json!({ "name": "request_tool_forge", "description": "提交动态能力扩展需求并触发独立造工具工作流（审核->规划->审批->开发->测试->发布入 ToolHub）", "inputSchema": { "type": "object", "required": ["title", "problem_statement"], "properties": { "project_id": { "type": "string" }, "title": { "type": "string" }, "problem_statement": { "type": "string" }, "desired_tool_key": { "type": "string" }, "suggested_runtime": { "type": "string", "enum": ["script", "http_template", "composite", "mcp_adapter", "wasm"] }, "mode": { "type": "string", "enum": ["wait_and_resume", "async"] } } } }),
        json!({ "name": "list_capability_requests", "description": "查询动态能力扩展与独立造工具工单状态列表", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" }, "origin_run_id": { "type": "string" }, "status": { "type": "string" } } } }),
        json!({ "name": "get_run_preview", "description": "获取 Run 产出的静态站点在线预览元信息", "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" } } } }),
        json!({ "name": "evaluate_run", "description": "执行或获取 Run 的六维度质量评估与优化建议", "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" } } } }),
        json!({ "name": "list_evolution_findings", "description": "查看项目资产 RSI 诊断问题列表", "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "list_evolution_proposals", "description": "查看项目资产进化提案列表", "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "release_evolution_proposal", "description": "全量发布并生效指定 RSI 进化提案", "inputSchema": { "type": "object", "required": ["proposal_id"], "properties": { "proposal_id": { "type": "string" } } } }),
        json!({ "name": "list_runners", "description": "列出可用远程执行机 Runners 及其在线状态", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "create_runner_bind_code", "description": "生成远程执行机一次性绑定码", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" }, "label": { "type": "string" } } } }),
        json!({ "name": "list_business_domains", "description": "列出平台业务域治理目录", "inputSchema": { "type": "object" } }),
        json!({ "name": "get_business_domain_report", "description": "获取各业务域交付效能 P50/P95 与成本汇总报告", "inputSchema": { "type": "object", "properties": { "days": { "type": "integer" } } } }),
        json!({ "name": "list_mrs", "description": "列出项目 MR/PR 交付追踪状态", "inputSchema": { "type": "object", "required": ["project_id"], "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "list_notification_bots", "description": "列出企微/飞书/钉钉通知机器人通道", "inputSchema": { "type": "object", "properties": { "project_id": { "type": "string" } } } }),
        json!({ "name": "test_notification_bot", "description": "触发指定通知机器人的连通性测试", "inputSchema": { "type": "object", "required": ["bot_id"], "properties": { "bot_id": { "type": "string" } } } }),
        json!({ "name": "list_shared_schedules", "description": "浏览团队共享定时任务市场", "inputSchema": { "type": "object" } }),
        json!({ "name": "pause_run", "description": "暂停正在执行的 Run（支持 after_current 优雅暂停或 immediate 立即暂停）", "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "mode": { "type": "string", "enum": ["after_current", "immediate"] } } } }),
        json!({ "name": "resume_run", "description": "恢复已暂停的 Run（支持附带变量补丁与引导意见）", "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "variables_patch": { "type": "object" }, "feedback": { "type": "string" }, "node_id": { "type": "string" } } } }),
        json!({ "name": "set_run_breakpoints", "description": "动态设置或清空 Run 节点执行前后断点", "inputSchema": { "type": "object", "required": ["run_id"], "properties": { "run_id": { "type": "string" }, "before": { "type": "array", "items": { "type": "string" } }, "after": { "type": "array", "items": { "type": "string" } } } } }),
        json!({ "name": "submit_node_input", "description": "向等待输入/暂停断点中的节点提交结构化表单输入、放行或引导重跑", "inputSchema": { "type": "object", "required": ["run_id", "node_id"], "properties": { "run_id": { "type": "string" }, "node_id": { "type": "string" }, "action": { "type": "string", "enum": ["submit", "continue", "approve", "guide", "jump", "reject"] }, "values": { "type": "object" }, "feedback": { "type": "string" }, "jump_to": { "type": "string" } } } }),
        json!({ "name": "list_jump_targets", "description": "查询节点合法可跳转的前置节点清单与影响预览", "inputSchema": { "type": "object", "required": ["run_id", "node_id"], "properties": { "run_id": { "type": "string" }, "node_id": { "type": "string" } } } }),
        json!({ "name": "jump_to_node", "description": "跳转到指定前置节点并重置受影响下游子图重跑", "inputSchema": { "type": "object", "required": ["run_id", "target_node_id"], "properties": { "run_id": { "type": "string" }, "from_node_id": { "type": "string" }, "target_node_id": { "type": "string" }, "reason": { "type": "string" }, "feedback": { "type": "string" }, "inputs": { "type": "object" }, "variables_patch": { "type": "object" }, "workspace_policy": { "type": "string", "enum": ["keep", "rollback_git"] } } } }),
    ]
}

pub(crate) fn uuid_field(args: &Value, k: &str) -> Result<Uuid, String> {
    args.get(k)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .ok_or_else(|| format!("缺少必填 UUID 参数 `{k}`"))
        .and_then(|s| Uuid::parse_str(s).map_err(|_| format!("参数 `{k}` 不是合法 UUID: {s}")))
}

pub(crate) fn opt_uuid_field(args: &Value, k: &str) -> Result<Option<Uuid>, String> {
    match args.get(k).and_then(|v| v.as_str()).map(str::trim) {
        None | Some("") => Ok(None),
        Some(s) => Uuid::parse_str(s)
            .map(Some)
            .map_err(|_| format!("参数 `{k}` 不是合法 UUID: {s}")),
    }
}

/// 分发调用扩展 MCP 工具。
pub async fn invoke_ext_tool(
    state: AppState,
    auth: AuthUser,
    tool: &str,
    args: Value,
) -> Result<Value, String> {
    match tool {
        "assistant_chat" => {
            let req: flow_protocol::AssistantChatRequest =
                serde_json::from_value(args).map_err(|e| format!("参数解析失败: {e}"))?;
            let Json(v) = assistant::assistant_chat(State(state), auth, Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_assistant_sessions" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = assistant::list_sessions(
                State(state),
                auth,
                Query(assistant::ListSessionsQuery { project_id: pid }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "search_knowledge" => {
            let req: knowledge_markets::KnowledgeSearchReq =
                serde_json::from_value(args).map_err(|e| format!("参数解析失败: {e}"))?;
            let Json(v) = knowledge_markets::search_knowledge(State(state), auth, Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_knowledge_connectors" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = knowledge_markets::list_knowledge_connectors(
                State(state),
                auth,
                Query(knowledge_markets::KnowledgeListQuery { project_id: pid }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_mcp_market" => {
            let q = args
                .get("q")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let Json(v) = knowledge_markets::list_mcp_market(
                auth,
                Query(knowledge_markets::MarketQuery { q }),
            )
            .await;
            Ok(v)
        }
        "install_mcp_market" => {
            let slug = args
                .get("slug")
                .and_then(|v| v.as_str())
                .ok_or("缺少 slug")?
                .to_string();
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = knowledge_markets::install_mcp_market(
                State(state),
                auth,
                Path(slug.clone()),
                Json(knowledge_markets::InstallMarketReq {
                    project_id: pid,
                    slug: Some(slug),
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_skillhub" => {
            let q = args
                .get("q")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let Json(v) =
                knowledge_markets::list_skillhub(auth, Query(knowledge_markets::MarketQuery { q }))
                    .await;
            Ok(v)
        }
        "install_skillhub" => {
            let slug = args
                .get("slug")
                .and_then(|v| v.as_str())
                .ok_or("缺少 slug")?
                .to_string();
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = knowledge_markets::install_skillhub(
                State(state),
                auth,
                Json(knowledge_markets::InstallMarketReq {
                    project_id: pid,
                    slug: Some(slug),
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_toolhub" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let q = args
                .get("q")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let runtime_kind = args
                .get("runtime_kind")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let published_only = args
                .get("published_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let Json(v) = toolhub::list_tools(
                State(state),
                auth,
                Query(toolhub::ListToolHubQuery {
                    project_id: pid,
                    q,
                    runtime_kind,
                    status: None,
                    published_only,
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "get_toolhub_tool" => {
            let tid = uuid_field(&args, "tool_id")?;
            let Json(v) = toolhub::get_tool(State(state), auth, Path(tid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "request_tool_forge" => {
            let req: capability_requests::CreateCapabilityRequestBody =
                serde_json::from_value(args).map_err(|e| format!("参数解析失败: {e}"))?;
            let Json(v) =
                capability_requests::create_capability_request(State(state), auth, Json(req))
                    .await
                    .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_capability_requests" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let origin_run_id = opt_uuid_field(&args, "origin_run_id")?;
            let status = args
                .get("status")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let Json(v) = capability_requests::list_capability_requests(
                State(state),
                auth,
                Query(capability_requests::ListCapabilityRequestsQuery {
                    project_id: pid,
                    origin_run_id,
                    status,
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "get_run_preview" => {
            let rid = uuid_field(&args, "run_id")?;
            let Json(v) = previews_issues::get_run_preview(State(state), auth, Path(rid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "evaluate_run" => {
            let rid = uuid_field(&args, "run_id")?;
            let Json(v) = eval_evolution::evaluate_run_now(State(state), auth, Path(rid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_evolution_findings" => {
            let pid = uuid_field(&args, "project_id")?;
            let Json(v) = eval_evolution::list_findings(State(state), auth, Path(pid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_evolution_proposals" => {
            let pid = uuid_field(&args, "project_id")?;
            let Json(v) = eval_evolution::list_proposals(State(state), auth, Path(pid))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "release_evolution_proposal" => {
            let id = uuid_field(&args, "proposal_id")?;
            let Json(v) = eval_evolution::release_proposal(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_runners" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = runners::list_runners(
                State(state),
                auth,
                Query(runners::ListRunnersQuery { project_id: pid }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "create_runner_bind_code" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let label = args
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let Json(v) = runners::create_bind_code(
                State(state),
                auth,
                Json(runners::CreateBindCodeReq {
                    project_id: pid,
                    label,
                    ttl_minutes: 30,
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_business_domains" => {
            let Json(v) = governance::list_business_domains(State(state), auth)
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "get_business_domain_report" => {
            let days = args.get("days").and_then(|v| v.as_i64()).map(|n| n as i32);
            let Json(v) = governance::get_business_domain_report(
                State(state),
                auth,
                Query(governance::ReportQuery { days }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_mrs" => {
            let pid = uuid_field(&args, "project_id")?;
            let Json(v) = previews_issues::list_mrs(
                State(state),
                auth,
                Path(pid),
                Query(previews_issues::MrsQuery { issue_id: None }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_notification_bots" => {
            let pid = opt_uuid_field(&args, "project_id")?;
            let Json(v) = bots_rooms::list_bots(
                State(state),
                auth,
                Query(bots_rooms::BotListQuery {
                    project_id: pid,
                    bot_id: None,
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "test_notification_bot" => {
            let id = uuid_field(&args, "bot_id")?;
            let Json(v) = bots_rooms::test_bot(State(state), auth, Path(id))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_shared_schedules" => {
            let Json(v) = schedules_ext::list_shared_schedules(State(state), auth)
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "pause_run" => {
            let rid = uuid_field(&args, "run_id")?;
            let bytes = Bytes::from(serde_json::to_vec(&args).unwrap_or_default());
            let Json(v) = runs::pause_run(State(state), auth, Path(rid), bytes)
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "resume_run" => {
            let rid = uuid_field(&args, "run_id")?;
            let bytes = Bytes::from(serde_json::to_vec(&args).unwrap_or_default());
            let Json(v) = runs::resume_run(State(state), auth, Path(rid), bytes)
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "set_run_breakpoints" => {
            let rid = uuid_field(&args, "run_id")?;
            let req: flow_protocol::RuntimeBreakpoints =
                serde_json::from_value(args).map_err(|e| format!("断点参数无效: {e}"))?;
            let Json(v) =
                run_interactions::set_run_breakpoints(State(state), auth, Path(rid), Json(req))
                    .await
                    .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "submit_node_input" => {
            let rid = uuid_field(&args, "run_id")?;
            let nid = args
                .get("node_id")
                .and_then(|v| v.as_str())
                .ok_or("缺少 node_id")?
                .to_string();
            let req: run_interactions::SubmitNodeInputReq =
                serde_json::from_value(args).map_err(|e| format!("交互输入参数无效: {e}"))?;
            let Json(v) = run_interactions::submit_node_input(
                State(state),
                auth,
                Path((rid, nid)),
                Json(req),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "list_jump_targets" => {
            let rid = uuid_field(&args, "run_id")?;
            let nid = args
                .get("node_id")
                .and_then(|v| v.as_str())
                .ok_or("缺少 node_id")?
                .to_string();
            let Json(v) = run_interactions::list_jump_targets(State(state), auth, Path((rid, nid)))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        "jump_to_node" => {
            let rid = uuid_field(&args, "run_id")?;
            let req: run_interactions::JumpToNodeReq =
                serde_json::from_value(args).map_err(|e| format!("跳转参数无效: {e}"))?;
            let Json(v) = run_interactions::jump_to_node(State(state), auth, Path(rid), Json(req))
                .await
                .map_err(|e| e.to_string())?;
            Ok(v)
        }
        other => Err(format!("未知 MCP 工具 `{other}`")),
    }
}

/// 公开操作与 MCP 能力清单目录（类似 OpenAPI + MCP Operations 发现端点）。
pub async fn capabilities_manifest() -> Json<Value> {
    Json(json!({
        "service": "zhuye-flow",
        "version": env!("CARGO_PKG_VERSION"),
        "mcp_endpoint": "/mcp",
        "openapi_endpoint": "/api/v1/system/openapi.json",
        "executors": flow_domain::builtin_executor_catalog(),
        "mcp_tools": extra_tool_defs(),
    }))
}
