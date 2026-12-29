//! `flow-domain` —— `ZhuYe-Flow` 纯业务逻辑与规则校验层（L1）。
//!
//! 严禁在本 crate 中引入数据库连接池或 HTTP 框架依赖，确保控制面与执行面
//! 共用同一套无副作用、易单测的规则真源。

#![deny(warnings)]

pub mod agent_runtime_resolve;
pub mod approval_evidence;
pub mod cron;
pub mod executor_models_codec;
pub mod executors;
pub mod git_repo;
pub mod graph;
pub mod graph_jump;
pub mod inheritance;
pub mod input_validation;
pub mod manager_policy;
pub mod notify;
pub mod outbound;
pub mod package;
pub mod preflight;
pub mod preflight_dataflow;
pub mod preflight_factory;
pub mod preflight_topology;
pub mod preview_truncate;
pub mod pricing;
pub mod rbac;
pub mod roadmap_collab;
pub mod roadmap_runtime;
pub mod run_eval;
pub mod sandbox_policy;
pub mod sandbox_tier;
pub mod sandbox_validation;
pub mod sanitize;
pub mod sanitize_display;
pub mod schedule_guard;
pub mod security;
pub mod subflow_policy;
pub mod template;
pub mod toml_codec;
pub mod toolhub_validation;
pub mod toolhub_validation_extra;
pub mod triage;
pub mod vault;

pub use agent_runtime_resolve::{ResolvedAgentRuntime, merge_asset_list, resolve_agent_runtime};
pub use approval_evidence::{
    ApprovalWaitExplanation, approval_allows_actor, build_approval_wait_reason,
};
pub use executor_models_codec::{
    build_models_list_url, default_api_protocol_for_executor, inject_executor_config_env,
    normalize_model_ids, parse_models_list_response,
};
pub use executors::{builtin_executor_catalog, is_supported_executor};
pub use git_repo::{
    derive_repo_name, generate_work_branch, normalize_work_branch_prefix, validate_branch_name,
    validate_repo_url, validate_repo_url_with_policy, validate_workspace_rel_path,
};
pub use graph::{
    GraphValidationError, compute_rework_reset_set, evaluate_join_readiness,
    resolve_effective_edges, select_outgoing_edges, validate_workflow_ir, worst_case_step_budget,
};
pub use graph_jump::{
    cleanup_reset_subgraph_variables, compute_jump_impact, compute_predecessors,
    validate_jump_target,
};
pub use inheritance::{InheritanceError, merge_workflow_inheritance, resolve_inheritance_chain};
pub use input_validation::{ValidatedInputs, validate_and_normalize_inputs};
pub use manager_policy::{
    MANAGER_CACHE_BLOB_REL_PATH, MANAGER_CACHE_LOCAL_REL_PATH, MANAGER_NODE_ID, ManagerPromptInput,
    format_cached_reports_for_prompt, format_manager_prompt, parse_manager_decision,
    truncate_log_head_tail, validate_manager_decision, validate_manager_spec,
};
pub use notify::{
    NotifyTemplateVars, build_channel_payload, hmac_sha256_hex, render_notification_text,
    render_notification_text_strict,
};
pub use outbound::{
    MAX_OUTBOUND_RESPONSE_BYTES, allow_private_http_from_env, parse_http_url_authority,
    validate_outbound_url, validate_outbound_url_static,
};
pub use preflight::{
    ExtendedPreflightInput, run_preflight, run_preflight_extended, run_preflight_with_sandboxes,
};
pub use preflight_topology::{check_topology_and_template_refs, extract_node_refs_in_templates};
pub use preview_truncate::{
    DEFAULT_COMMAND_PREVIEW_BYTES, DEFAULT_TOOL_PREVIEW_BYTES, truncate_head_tail_utf8,
    truncate_preview_utf8,
};
pub use pricing::{
    CostLine, CostReport, ModelPricing, PricingTable, UsageSlice, build_cost_report,
    project_cost_line,
};
pub use rbac::{PlatformRole, ProjectRole, RbacAction, check_project_permission};
pub use roadmap_collab::{
    apply_graph_patch_ops, compute_routing_role_fingerprints, detect_routing_role_drift,
    extract_entity_references, intersect_actor_scopes,
};
pub use roadmap_runtime::{
    PosteriorSample, compute_beta_binomial_score, compute_partial_execution_set,
    hash_checkpoint_state, runner_satisfies_capabilities, should_quarantine_callback,
};
pub use run_eval::{ComputedRunEval, RunEvalInput, compute_run_evaluation};
pub use sandbox_policy::{
    apply_sandbox_patch, compute_sandbox_spec_hash, domain_matches_allowlist, is_blocked_ip,
    resolve_effective_sandbox, validate_allowed_domain, validate_sandbox_override,
    validate_sandbox_spec,
};
pub use sanitize::{
    is_sensitive_field_name, redact_json_value, redact_named_fields, redact_secrets,
    redact_with_values,
};
pub use security::{
    MIN_PASSWORD_LEN, constant_time_eq, is_weak_or_placeholder_secret, pat_scope_allows,
    validate_password_strength,
};
pub use subflow_policy::{
    HARD_MAX_SUBFLOW_DEPTH, SUBFLOW_CHAIN_VAR, SUBFLOW_DEPTH_VAR, SubflowGuardInput,
    SubflowGuardOutcome, build_child_guard_vars, evaluate_subflow_invocation_guard,
    extract_subflow_chain, extract_subflow_depth, strip_reserved_subflow_vars,
};
pub use template::{
    RenderedNodeScope, TemplateError, eval_skip_condition_strict, render_str_strict,
    render_value_strict, resolve_node_scope,
};
pub use toml_codec::{
    ChainResolveError, ChainResolver, ChainStep, ParentWorkflowSource, WorkflowCodecError,
    parse_and_validate_toml, parse_toml_document, resolve_and_validate_toml, to_toml_pretty,
};
pub use toolhub_validation::{
    CAPABILITY_FORGE_GUARD_VAR, CapabilityGuardInput, CapabilityGuardOutcome,
    MAX_COMPOSITE_TOOL_DEPTH, RESERVED_HOST_TOOL_NAMES, check_toolhub_preflight,
    evaluate_capability_request_guard, resolve_bound_toolhub_specs, validate_semver,
    validate_tool_key, validate_toolhub_spec,
};
pub use toolhub_validation_extra::validate_wasm_artifact_uri;
pub use triage::{
    ExistingIssueDigest, WorkflowDigest, build_triage_suggestions, render_question_markdown,
    validate_question_spec, validate_triage_decision,
};
pub use vault::{CredentialVault, VaultError, mask_secret_preview};
