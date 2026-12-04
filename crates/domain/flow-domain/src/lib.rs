//! `flow-domain` —— `ZhuYe-Flow` 纯业务逻辑与规则校验层（L1）。
//!
//! 严禁在本 crate 中引入数据库连接池或 HTTP 框架依赖，确保控制面与执行面
//! 共用同一套无副作用、易单测的规则真源。

#![deny(warnings)]

pub mod graph;
pub mod inheritance;
pub mod preflight;
pub mod rbac;
pub mod sanitize;
pub mod template;
pub mod toml_codec;
pub mod vault;

pub use graph::{
    GraphValidationError, compute_rework_reset_set, evaluate_join_readiness,
    resolve_effective_edges, select_outgoing_edges, validate_workflow_ir, worst_case_step_budget,
};
pub use inheritance::{InheritanceError, merge_workflow_inheritance, resolve_inheritance_chain};
pub use preflight::run_preflight;
pub use rbac::{PlatformRole, ProjectRole, RbacAction, check_project_permission};
pub use sanitize::{redact_json_value, redact_secrets};
pub use template::{
    RenderedNodeScope, TemplateError, eval_skip_condition_strict, render_str_strict,
    render_value_strict, resolve_node_scope,
};
pub use toml_codec::{
    WorkflowCodecError, parse_and_validate_toml, parse_toml_document, resolve_and_validate_toml,
    to_toml_pretty,
};
pub use vault::{CredentialVault, VaultError, mask_secret_preview};
