#![deny(warnings)]
//! P1–P2 演进路线图扩展路由挂载（保持 `router_ext.rs` ≤ 500 行）。

use axum::Router;
use axum::routing::{delete, get, patch, post, put};

use crate::AppState;
use crate::routes::{
    activity_backlinks, pm_roadmap, pm_roadmap_views, project_events, run_fork_ops,
    studio_debug_ops,
};

/// 挂载多态指派、看板交接、Cycles/Modules、线程化评论/反向引用、Pin/Fork/交接与 RSI 漏斗路由。
pub fn mount_roadmap_routes(router: Router<AppState>) -> Router<AppState> {
    router
        .route(
            "/projects/{id}/events",
            get(project_events::stream_project_events),
        )
        // P1-1 多态指派、看板交接规则与自唤醒
        .route("/issues/{id}/assign-actor", put(pm_roadmap::assign_actor))
        .route(
            "/projects/{id}/handoff-rules",
            get(pm_roadmap::list_handoff_rules).post(pm_roadmap::upsert_handoff_rule),
        )
        .route(
            "/projects/{id}/handoff-rules/{rule_id}",
            delete(pm_roadmap::delete_handoff_rule),
        )
        .route(
            "/issues/{id}/wakeups",
            get(pm_roadmap::list_wakeups).post(pm_roadmap::create_wakeup),
        )
        // P2-3 Cycles、Modules、Relations、Views 与排期
        .route(
            "/projects/{id}/cycles",
            get(pm_roadmap_views::list_cycles).post(pm_roadmap_views::create_cycle),
        )
        .route(
            "/projects/{id}/cycles/{cycle_id}",
            delete(pm_roadmap_views::delete_cycle),
        )
        .route(
            "/projects/{id}/cycles/{cycle_id}/issues",
            post(pm_roadmap_views::add_issue_to_cycle),
        )
        .route(
            "/projects/{id}/cycles/{cycle_id}/issues/{issue_id}",
            delete(pm_roadmap_views::remove_issue_from_cycle),
        )
        .route(
            "/projects/{id}/modules",
            get(pm_roadmap_views::list_modules).post(pm_roadmap_views::create_module),
        )
        .route(
            "/projects/{id}/modules/{module_id}",
            delete(pm_roadmap_views::delete_module),
        )
        .route(
            "/projects/{id}/modules/{module_id}/issues",
            post(pm_roadmap_views::add_issue_to_module),
        )
        .route(
            "/projects/{id}/modules/{module_id}/issues/{issue_id}",
            delete(pm_roadmap_views::remove_issue_from_module),
        )
        .route(
            "/projects/{id}/issue-relations",
            get(pm_roadmap_views::list_relations).post(pm_roadmap_views::create_relation),
        )
        .route(
            "/projects/{id}/issue-relations/{relation_id}",
            delete(pm_roadmap_views::delete_relation),
        )
        .route(
            "/projects/{id}/issue-views",
            get(pm_roadmap_views::list_views).post(pm_roadmap_views::create_view),
        )
        .route(
            "/projects/{id}/issue-views/{view_id}",
            delete(pm_roadmap_views::delete_view),
        )
        .route(
            "/issues/{id}/schedule",
            patch(pm_roadmap_views::update_issue_schedule),
        )
        // P1-5 线程化评论分层、活动流与反向引用
        .route(
            "/issues/{id}/threaded-comments",
            get(activity_backlinks::list_threaded_comments)
                .post(activity_backlinks::add_threaded_comment),
        )
        .route(
            "/projects/{id}/activities",
            get(activity_backlinks::list_activities),
        )
        .route(
            "/projects/{id}/backlinks",
            get(activity_backlinks::list_backlinks),
        )
        // P1-3 Pin Data 与单节点调试试跑
        .route("/workflows/{id}/pins", get(studio_debug_ops::list_pins))
        .route(
            "/workflows/{id}/pins/{node_id}",
            put(studio_debug_ops::upsert_pin).delete(studio_debug_ops::delete_pin),
        )
        .route(
            "/workflows/{id}/nodes/{node_id}/test-run",
            post(studio_debug_ops::test_run_node),
        )
        // P1-4 增量图编排补丁与工作区双向租约交接
        .route("/studio/patch-graph", post(studio_debug_ops::patch_graph))
        .route(
            "/projects/{id}/handoff-jobs",
            get(studio_debug_ops::list_handoff_jobs).post(studio_debug_ops::create_handoff_job),
        )
        .route(
            "/projects/{id}/handoff-jobs/{job_id}/finish",
            post(studio_debug_ops::finish_handoff_job),
        )
        // P2-1 非破坏式 Checkpoint / Fork / A-B 对比
        .route(
            "/runs/{id}/checkpoints",
            get(run_fork_ops::list_run_checkpoints),
        )
        .route("/runs/{id}/fork", post(run_fork_ops::fork_run))
        .route(
            "/runs/{id}/compare/{other_id}",
            get(run_fork_ops::compare_runs),
        )
        // P2-4 认领漏斗、执行机能力位与 RSI 后验归因
        .route("/ops/claim-funnel", get(run_fork_ops::get_claim_funnel))
        .route(
            "/runners/{id}/capabilities",
            put(run_fork_ops::update_runner_capabilities),
        )
        .route(
            "/evolution/proposals/{id}/replays",
            get(run_fork_ops::list_evo_replays).post(run_fork_ops::record_evo_replay),
        )
        .route(
            "/evolution/posterior-score",
            post(run_fork_ops::compute_posterior),
        )
}
