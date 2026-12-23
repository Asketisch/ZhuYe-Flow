#![deny(warnings)]
//! 控制面 REST 与 SSE 路由模块化入口。

pub mod account_settings;
pub mod analytics;
pub mod approvals;
pub mod assets_extra;
pub mod assistant;
pub mod assistant_drafts;
pub mod bots_rooms;
pub mod catalog;
pub mod credentials;
pub mod eval_evolution;
pub mod governance;
pub mod issues;
pub mod knowledge_markets;
pub mod mcp_gateway;
pub mod mcp_tools_ext;
pub mod ops;
pub mod previews_issues;
pub mod pricing;
pub mod projects;
pub mod repositories;
pub mod run_control;
pub mod run_endpoint;
pub mod run_events_pump;
pub mod run_events_ws;
pub mod run_interactions;
pub mod run_manager;
pub mod run_progress;
pub mod runners;
pub mod runs;
pub mod sandbox_console;
pub mod sandbox_streams;
pub mod sandboxes;
pub mod schedules_ext;
pub mod workflows;
pub mod workspace;
