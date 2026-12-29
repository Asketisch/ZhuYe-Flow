#![deny(warnings)]
//! 扩展控制面路由注册（保持 `lib.rs` 精简在 500 行以内）。

use axum::Router;
use axum::routing::{delete, get, post, put};

use crate::AppState;
use crate::routes::{
    account_settings, approvals_evidence, assistant, bots_rooms, capability_requests,
    eval_evolution, governance, knowledge_markets, mcp_tools_ext, previews_issues, pricing,
    run_interactions, run_manager, run_progress, runners, sandbox_console, sandbox_streams,
    schedules_ext, toolhub, triage, workspace,
};

/// 将个人设置、治理、知识库、市场、通知通道、预览、AI 工作台、评估/进化与 Runners 路由挂载至 `/api/v1`。
pub fn mount_extended_routes(router: Router<AppState>) -> Router<AppState> {
    let router = router
        // 个人配置、PAT 揭示、Git 凭据、GitHub 连接与执行器模型目录
        .route(
            "/users/me/preferences",
            get(account_settings::get_my_preferences).put(account_settings::update_my_preferences),
        )
        .route(
            "/users/me/git-credentials",
            get(account_settings::list_my_git_credentials)
                .post(account_settings::add_my_git_credential),
        )
        .route(
            "/users/me/git-credentials/{id}",
            delete(account_settings::delete_my_git_credential),
        )
        .route(
            "/auth/github",
            put(account_settings::connect_github).delete(account_settings::disconnect_github),
        )
        .route(
            "/auth/api-tokens/{id}/reveal",
            get(account_settings::reveal_api_token),
        )
        .route(
            "/platform/accounts/{id}/disable",
            post(account_settings::disable_platform_account),
        )
        .route(
            "/platform/accounts/{id}/enable",
            post(account_settings::enable_platform_account),
        )
        .route(
            "/platform/accounts/{id}/reset-password",
            post(account_settings::reset_account_password),
        )
        .route(
            "/platform/hosts",
            get(account_settings::list_host_trust).post(account_settings::save_host_trust),
        )
        .route(
            "/platform/hosts/{id}",
            delete(account_settings::delete_host_trust),
        )
        .route(
            "/executor-models",
            get(account_settings::list_executor_models),
        )
        // 业务域、项目归档恢复与入组申请
        .route(
            "/business-domains",
            get(governance::list_business_domains).post(governance::create_business_domain),
        )
        .route(
            "/business-domains/{id}",
            delete(governance::delete_business_domain),
        )
        .route(
            "/projects/{id}/business-domain",
            post(governance::assign_project_domain),
        )
        .route(
            "/projects/{id}/business-domain-assignments",
            get(governance::list_project_domain_assignments),
        )
        .route(
            "/business-domain-report",
            get(governance::get_business_domain_report),
        )
        .route("/projects/{id}", delete(governance::archive_project))
        .route("/projects/{id}/restore", post(governance::restore_project))
        .route(
            "/projects/{id}/join-requests",
            get(governance::list_join_requests).post(governance::create_join_request),
        )
        .route(
            "/project-join-requests/{id}/approve",
            post(governance::approve_join_request),
        )
        .route(
            "/project-join-requests/{id}/reject",
            post(governance::reject_join_request),
        )
        .route(
            "/project-join-requests/{id}/withdraw",
            post(governance::withdraw_join_request),
        )
        // 知识库连接器、MCP 市场与 SkillHub 商店
        .route(
            "/knowledge/connectors",
            get(knowledge_markets::list_knowledge_connectors)
                .post(knowledge_markets::create_knowledge_connector),
        )
        .route(
            "/knowledge/connectors/{id}",
            delete(knowledge_markets::delete_knowledge_connector),
        )
        .route(
            "/knowledge/connectors/{id}/toggle",
            post(knowledge_markets::toggle_knowledge_connector),
        )
        .route(
            "/knowledge/connectors/{id}/check",
            post(knowledge_markets::check_knowledge_connector),
        )
        .route(
            "/knowledge/search",
            post(knowledge_markets::search_knowledge),
        )
        .route(
            "/knowledge/usage",
            get(knowledge_markets::list_knowledge_usage),
        )
        .route("/mcp-market", get(knowledge_markets::list_mcp_market))
        .route(
            "/mcp-market/{slug}/install",
            post(knowledge_markets::install_mcp_market),
        )
        .route("/skillhub/skills", get(knowledge_markets::list_skillhub))
        .route(
            "/skillhub/install",
            post(knowledge_markets::install_skillhub),
        )
        // 内置 ToolHub 与动态能力扩展造工具工单
        .route(
            "/toolhub/tools",
            get(toolhub::list_tools).post(toolhub::create_tool),
        )
        .route("/toolhub/tools/{id}", get(toolhub::get_tool))
        .route(
            "/toolhub/tools/{id}/versions",
            get(toolhub::list_tool_versions),
        )
        .route("/toolhub/tools/{id}/publish", post(toolhub::publish_tool))
        .route(
            "/toolhub/tools/{id}/deprecate",
            post(toolhub::deprecate_tool),
        )
        .route("/toolhub/tools/{id}/rollback", post(toolhub::rollback_tool))
        .route("/toolhub/tools/{id}/install", post(toolhub::install_tool))
        .route(
            "/toolhub/tools/{id}/metrics",
            get(crate::routes::toolhub_iterate::get_tool_metrics),
        )
        .route(
            "/toolhub/tools/{id}/iterate",
            post(crate::routes::toolhub_iterate::iterate_tool),
        )
        .route("/toolhub/validate", post(toolhub::validate_tool))
        .route(
            "/projects/{id}/toolhub-policy",
            get(toolhub::get_project_policy).put(toolhub::update_project_policy),
        )
        .route(
            "/capability-requests",
            get(capability_requests::list_capability_requests)
                .post(capability_requests::create_capability_request),
        )
        .route(
            "/capability-requests/{id}",
            get(capability_requests::get_capability_request),
        )
        // 通知机器人与团队协作室
        .route(
            "/notification-bots",
            get(bots_rooms::list_bots).post(bots_rooms::create_bot),
        )
        .route("/notification-bots/{id}", delete(bots_rooms::delete_bot))
        .route(
            "/notification-bots/{id}/toggle",
            post(bots_rooms::toggle_bot),
        )
        .route("/notification-bots/{id}/test", post(bots_rooms::test_bot))
        .route("/notification-deliveries", get(bots_rooms::list_deliveries))
        .route(
            "/projects/{id}/rooms",
            get(bots_rooms::list_rooms).post(bots_rooms::create_room),
        )
        .route(
            "/projects/{id}/rooms/{rid}",
            delete(bots_rooms::delete_room),
        )
        .route(
            "/rooms/{id}/messages",
            get(bots_rooms::list_room_messages).post(bots_rooms::post_room_message),
        )
        // 静态产物预览、Run 接管、需求澄清与 MR 交付
        .route("/runs/{id}/preview", get(previews_issues::get_run_preview))
        .route(
            "/runs/{id}/preview/stop",
            post(previews_issues::stop_run_preview),
        )
        .route(
            "/runs/{id}/preview/site/",
            get(previews_issues::serve_preview_index),
        )
        .route(
            "/runs/{id}/preview/site/{*path}",
            get(previews_issues::serve_preview_path),
        )
        .route("/runs/{id}/takeover", post(previews_issues::takeover_run))
        .route("/runs/{id}/release", post(previews_issues::release_run))
        // 全节点暂停断点、结构化等待输入与前置节点跳转
        .route(
            "/runs/{id}/nodes/{node_id}/input",
            post(run_interactions::submit_node_input),
        )
        .route(
            "/runs/{id}/nodes/{node_id}/jump-targets",
            get(run_interactions::list_jump_targets),
        )
        .route("/runs/{id}/jump", post(run_interactions::jump_to_node))
        .route(
            "/runs/{id}/breakpoints",
            put(run_interactions::set_run_breakpoints),
        )
        // 工作流级管理 Agent 介入决策与节点汇报缓存
        .route(
            "/runs/{id}/manager",
            get(run_manager::get_run_manager_overview),
        )
        .route(
            "/runs/{id}/manager/report-cache",
            get(run_manager::download_run_manager_report_cache),
        )
        // 默认大节点进度总览、单节点多轮下钻与运行中引导
        .route("/runs/{id}/progress", get(run_progress::get_run_progress))
        .route(
            "/runs/{id}/nodes/{node_id}/detail",
            get(run_progress::get_node_detail),
        )
        .route(
            "/runs/{id}/nodes/{node_id}/steer",
            post(run_progress::steer_run_node),
        )
        // 沙箱环境模板、配置更新、生命周期扩展、Inspect/日志/Stats/终端与 GC
        .route(
            "/sandbox-profiles",
            get(sandbox_console::list_profiles).post(sandbox_console::create_profile),
        )
        .route(
            "/sandbox-profiles/{id}",
            put(sandbox_console::update_profile).delete(sandbox_console::delete_profile),
        )
        .route(
            "/sandboxes/runtime-info",
            get(sandbox_console::get_sandbox_runtime_info),
        )
        .route("/sandboxes/gc", post(sandbox_console::gc_sandboxes))
        .route(
            "/sandboxes/tier-stats",
            get(crate::routes::sandboxes_tier::get_tier_stats),
        )
        .route(
            "/sandboxes/{id}/freeze",
            post(crate::routes::sandboxes_tier::freeze_sandbox),
        )
        .route(
            "/sandboxes/{id}/snapshot",
            post(crate::routes::sandboxes_tier::snapshot_sandbox),
        )
        .route(
            "/sandboxes/{id}/wake",
            post(crate::routes::sandboxes_tier::wake_sandbox),
        )
        .route(
            "/sandboxes/{id}/detach",
            post(crate::routes::sandboxes_tier::detach_sandbox),
        )
        .route(
            "/sandboxes/{id}/config",
            axum::routing::patch(sandbox_console::patch_sandbox),
        )
        .route(
            "/sandboxes/{id}/pause",
            post(sandbox_console::pause_sandbox),
        )
        .route(
            "/sandboxes/{id}/unpause",
            post(sandbox_console::unpause_sandbox),
        )
        .route(
            "/sandboxes/{id}/restart",
            post(sandbox_console::restart_sandbox),
        )
        .route(
            "/sandboxes/{id}/recreate",
            post(sandbox_console::recreate_sandbox),
        )
        .route(
            "/sandboxes/{id}/clone",
            post(sandbox_console::clone_sandbox),
        )
        .route(
            "/sandboxes/{id}/inspect",
            get(sandbox_console::get_sandbox_inspect),
        )
        .route("/sandboxes/{id}/top", get(sandbox_console::get_sandbox_top))
        .route(
            "/sandboxes/{id}/logs",
            get(sandbox_console::get_sandbox_logs),
        )
        .route(
            "/sandboxes/{id}/events",
            get(sandbox_console::list_sandbox_events),
        )
        .route(
            "/sandboxes/{id}/console/{kind}",
            get(sandbox_streams::stream_sandbox_console),
        )
        .route(
            "/sandboxes/{id}/terminal/ws",
            get(sandbox_streams::sandbox_terminal_ws),
        )
        .route("/issues/{id}/reopen", post(previews_issues::reopen_issue))
        .route("/issues/{id}/close", post(previews_issues::close_issue))
        .route("/issues/{id}/clarify", post(previews_issues::clarify_issue))
        .route(
            "/projects/{id}/mrs",
            get(previews_issues::list_mrs).post(previews_issues::create_mr),
        )
        .route("/mrs/{id}/sync", post(previews_issues::sync_mr_status))
        // 扩展 AI 定时任务与共享市场
        .route(
            "/projects/{id}/schedules-ext",
            get(schedules_ext::list_schedules_ext).post(schedules_ext::create_schedule_ext),
        )
        .route(
            "/projects/{id}/schedules-ext/{sid}/run",
            post(schedules_ext::run_schedule_ext_now),
        )
        .route(
            "/sandboxes/{id}/workspace/search",
            get(workspace::sbx_ws_search),
        )
        .route(
            "/sandboxes/{id}/workspace/log",
            get(workspace::sbx_ws_git_log),
        )
        .route(
            "/schedules/{id}/executions",
            get(schedules_ext::list_schedule_executions),
        )
        .route("/schedules/cron-preview", post(schedules_ext::preview_cron))
        .route(
            "/shared-schedule-tasks",
            get(schedules_ext::list_shared_schedules),
        )
        .route(
            "/shared-schedule-tasks/publish",
            post(schedules_ext::publish_shared_schedule),
        )
        .route(
            "/shared-schedule-tasks/{id}/install",
            post(schedules_ext::install_shared_schedule),
        )
        // Run 评估与 RSI 进化提案
        .route(
            "/runs/{id}/eval",
            get(eval_evolution::get_run_eval).post(eval_evolution::evaluate_run_now),
        )
        .route(
            "/runs/{id}/eval/recommendations/{rec_id}/apply",
            post(eval_evolution::apply_run_eval_recommendation),
        )
        .route(
            "/projects/{id}/evolution/findings",
            get(eval_evolution::list_findings).post(eval_evolution::create_finding),
        )
        .route(
            "/projects/{id}/evolution/proposals",
            get(eval_evolution::list_proposals).post(eval_evolution::create_proposal),
        )
        .route(
            "/evolution/proposals/{id}/replay",
            post(eval_evolution::replay_proposal),
        )
        .route(
            "/evolution/proposals/{id}/canary",
            post(eval_evolution::canary_proposal),
        )
        .route(
            "/evolution/proposals/{id}/release",
            post(eval_evolution::release_proposal),
        )
        .route(
            "/evolution/proposals/{id}/rollback",
            post(eval_evolution::rollback_proposal),
        )
        // 远程执行机 Runners 平面
        .route("/runners/bind-codes", post(runners::create_bind_code))
        .route("/runners/register", post(runners::register_runner))
        .route("/runners", get(runners::list_runners))
        .route(
            "/runners/{id}",
            put(runners::update_runner).delete(runners::delete_runner),
        )
        .route("/runners/heartbeat", post(runners::runner_heartbeat))
        .route("/runners/tasks/poll", post(runners::poll_runner_task))
        .route(
            "/runners/tasks/{task_id}/complete",
            post(runners::complete_runner_task),
        )
        .route(
            "/runners/{id}/tasks",
            get(runners::list_runner_tasks).post(runners::enqueue_runner_task),
        )
        // 模型费率卡与成本核算投影
        .route(
            "/pricing",
            get(pricing::list_pricing).post(pricing::create_pricing),
        )
        .route("/pricing/{id}", delete(pricing::delete_pricing))
        .route("/analytics/cost-report", get(pricing::get_cost_report))
        // AI 对话工作台
        .route("/assistant/models", get(assistant::list_assistant_models))
        .route(
            "/assistant/sessions",
            get(assistant::list_sessions).post(assistant::create_session),
        )
        .route(
            "/assistant/sessions/{id}",
            delete(assistant::delete_session),
        )
        .route(
            "/assistant/sessions/{id}/messages",
            get(assistant::list_messages),
        )
        .route(
            "/assistant/sessions/{id}/stream",
            get(assistant::stream_session_events),
        )
        .route("/assistant/chat", post(assistant::assistant_chat))
        .route(
            "/assistant/generations/{id}/steer",
            post(assistant::steer_generation),
        )
        .route(
            "/assistant/generations/{id}/cancel",
            post(assistant::cancel_generation),
        )
        .route(
            "/assistant/generations/{id}/confirm",
            post(assistant::confirm_generation),
        )
        // 审批内联证据包、分诊隔离队列与结构化澄清卡片回答
        .route(
            "/approvals/{id}/evidence",
            get(approvals_evidence::get_approval_evidence),
        )
        .route(
            "/projects/{id}/triage",
            get(triage::list_triage).post(triage::create_triage),
        )
        .route("/triage/{issue_id}", delete(triage::delete_triage))
        .route("/triage/{issue_id}/decide", post(triage::decide_triage))
        .route(
            "/issues/{issue_id}/comments/{comment_id}/answer",
            post(triage::answer_issue_question),
        )
        // 平台能力清单（MCP / OpenAPI 发现）
        .route("/capabilities", get(mcp_tools_ext::capabilities_manifest))
        .route(
            "/runs/{id}/subflows",
            get(crate::routes::subflows::list_run_subflows),
        )
        .route(
            "/runtime-profiles",
            get(crate::routes::runtime_profiles::list_runtime_profiles)
                .post(crate::routes::runtime_profiles::save_runtime_profile),
        )
        .route(
            "/runtime-profiles/{id}",
            put(crate::routes::runtime_profiles::update_runtime_profile)
                .delete(crate::routes::runtime_profiles::delete_runtime_profile),
        );
    let router = crate::routes::executor_configs::mount_routes(router);
    let router = crate::routes::schedule_guards::mount_routes(router);
    let router = crate::routes::mcp_guards::mount_routes(router);
    let router = crate::routes::workflow_packages::mount_stage_route(router);
    let router = crate::routes::prompt_suggestions::mount_routes(router);
    let router = crate::routes::observability::mount_schema_compat_route(router);
    crate::router_roadmap::mount_roadmap_routes(router)
}
