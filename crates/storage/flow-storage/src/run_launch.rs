//! Run 启动领域：快照冻结、扩展预检与统一启动入口。
//!
//! 「启动一个 Run」的完整语义（冻结快照 → 预检 → 分支校验 → 落库 →
//! Git/Issue 关联 → 广播 → 审计）此前在 HTTP 层、worker、引擎各有一份
//! 手写副本且语义漂移（定时路径跳过预检）。本模块是唯一实现，落点在
//! flow-storage：这是 flow-api / flow-worker / flow-engine 三方唯一
//! 共同依赖的层（红线 1 禁止 flow-api 依赖 flow-engine，故不能下沉引擎）。

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use flow_domain::validate_branch_name;
use flow_protocol::{
    AgentRoleSpec, McpServerSpec, PreflightReport, RuleSpec, SkillSpec, ToolHubSpec, WorkflowIr,
    WorkflowSnapshot,
};
use uuid::Uuid;

use crate::repos::catalog::CatalogRepo;
use crate::repos::toolhub::{ToolHubListFilter, ToolHubRepo};
use crate::repos::workflows::WorkflowRow;
use crate::{PgStorage, StorageError};

/// 冻结快照所需的目录资产清单（roles/skills/mcp/rules/toolhub/runtime_profiles/sandbox_profiles 装配中间态）。
#[derive(Default)]
pub struct CatalogSpecs {
    pub roles: BTreeMap<String, AgentRoleSpec>,
    pub skills: BTreeMap<String, SkillSpec>,
    pub mcp_servers: BTreeMap<String, McpServerSpec>,
    pub rules: BTreeMap<String, RuleSpec>,
    pub toolhub_tools: BTreeMap<String, ToolHubSpec>,
    pub runtime_profiles: BTreeMap<String, flow_protocol::AgentRuntimeProfileSpec>,
    pub sandbox_profiles: BTreeMap<String, flow_protocol::SandboxSpec>,
}

/// 从目录仓储加载项目作用域的资产清单（装配的唯一实现）。
pub async fn load_catalog_specs(
    catalog: &CatalogRepo,
    project_id: Option<Uuid>,
) -> Result<CatalogSpecs, StorageError> {
    let mut specs = CatalogSpecs::default();
    for r in catalog.list_roles(project_id).await? {
        if let Ok(spec) = serde_json::from_value(r.spec_json) {
            specs.roles.insert(r.key, spec);
        }
    }
    for s in catalog.list_skills(project_id).await? {
        let files: BTreeMap<String, String> =
            serde_json::from_value(s.files_json).unwrap_or_default();
        specs.skills.insert(
            s.key.clone(),
            SkillSpec {
                key: s.key,
                name: s.name,
                content: s.content,
                files,
            },
        );
    }
    for m in catalog.list_mcps(project_id).await? {
        if let Ok(spec) = serde_json::from_value(m.spec_json) {
            specs.mcp_servers.insert(m.key, spec);
        }
    }
    for rl in catalog.list_rules(project_id).await? {
        specs.rules.insert(
            rl.key.clone(),
            RuleSpec {
                key: rl.key,
                name: rl.name,
                description: rl.description,
                content: rl.content,
                priority: rl.priority,
                shared: rl.shared,
            },
        );
    }
    let toolhub_repo = ToolHubRepo::new(catalog.pool().clone());
    if let Ok(tools) = toolhub_repo
        .list_tools(ToolHubListFilter {
            project_id,
            published_only: true,
            ..Default::default()
        })
        .await
    {
        for t in tools {
            if let Ok(spec) = serde_json::from_value::<ToolHubSpec>(t.spec_json) {
                specs.toolhub_tools.insert(t.key, spec);
            }
        }
    }
    let rt_repo = crate::repos::RuntimeProfilesRepo::new(catalog.pool().clone());
    if let Ok(profiles) = rt_repo.list_visible(project_id).await {
        for p in profiles {
            if let Ok(spec) =
                serde_json::from_value::<flow_protocol::AgentRuntimeProfileSpec>(p.spec_json)
            {
                specs.runtime_profiles.insert(p.key, spec);
            }
        }
    }
    let sbx_prof_repo = crate::repos::SandboxProfilesRepo::new(catalog.pool().clone());
    if let Ok(profiles) = sbx_prof_repo.list_for_project(project_id, true).await {
        for p in profiles {
            if let Ok(spec) = serde_json::from_value::<flow_protocol::SandboxSpec>(p.spec_json) {
                specs.sandbox_profiles.insert(p.key, spec);
            }
        }
    }
    Ok(specs)
}

/// 以解析后的 IR 与目录清单装配冻结快照。
pub fn assemble_snapshot(
    ir: WorkflowIr,
    specs: CatalogSpecs,
    frozen_at: chrono::DateTime<Utc>,
) -> WorkflowSnapshot {
    WorkflowSnapshot {
        workflow: ir,
        roles: specs.roles,
        skills: specs.skills,
        mcp_servers: specs.mcp_servers,
        rules: specs.rules,
        toolhub_tools: specs.toolhub_tools,
        runtime_profiles: specs.runtime_profiles,
        sandbox_profiles: specs.sandbox_profiles,
        frozen_at,
    }
}

/// 解析工作流 IR：源为 Delta 文档时沿 `extends` 链回溯合并。
///
/// 链回溯/循环检测/合并的唯一实现是 `flow_domain::ChainResolver` 推进器；
/// 此处以 async 循环按需检索父蓝图。
async fn resolve_workflow_ir(
    storage: &PgStorage,
    project_id: Option<Uuid>,
    wf: &WorkflowRow,
) -> Result<WorkflowIr, StorageError> {
    if wf.source_toml.trim().is_empty()
        || !matches!(
            flow_domain::parse_toml_document(&wf.source_toml),
            Ok(flow_protocol::WorkflowTomlDocument::Delta(_))
        )
    {
        return serde_json::from_value(wf.resolved_ir.clone())
            .map_err(|e| StorageError::Backend(format!("IR 反序列化失败: {e}")));
    }

    let mut resolver = flow_domain::ChainResolver::new(&wf.source_toml).map_err(map_chain_error)?;
    let mut parents = std::collections::BTreeMap::new();
    loop {
        match resolver.advance(&parents).map_err(map_chain_error)? {
            flow_domain::ChainStep::Done(ir, _) => {
                return resolver
                    .finish(*ir)
                    .map_err(map_chain_error)
                    .map(|(ir, _)| ir);
            }
            flow_domain::ChainStep::NeedParent(key) => {
                let row = storage
                    .workflows()
                    .get_by_key(project_id, &key)
                    .await?
                    .ok_or_else(|| StorageError::NotFound(format!("缺失父蓝图 `{key}`")))?;
                let resolved_ir = if row.source_toml.trim().is_empty() {
                    Some(
                        serde_json::from_value(row.resolved_ir.clone()).map_err(|e| {
                            StorageError::Backend(format!("父蓝图 `{key}` IR 反序列化失败: {e}"))
                        })?,
                    )
                } else {
                    None
                };
                parents.insert(
                    key,
                    flow_domain::ParentWorkflowSource {
                        source_toml: row.source_toml,
                        resolved_ir,
                    },
                );
            }
        }
    }
}

/// 把领域链解析错误映射为仓储错误。
fn map_chain_error(e: flow_domain::ChainResolveError) -> StorageError {
    match e {
        flow_domain::ChainResolveError::Parse(m) | flow_domain::ChainResolveError::Merge(m) => {
            StorageError::InvalidInput(m)
        }
        flow_domain::ChainResolveError::ParentMissing(m) => {
            StorageError::NotFound(format!("缺失父蓝图 `{m}`"))
        }
        flow_domain::ChainResolveError::Cycle(m) => {
            StorageError::InvalidInput(format!("检测到工作流循环继承: {m}"))
        }
    }
}

/// 冻结工作流快照（已发布工作流优先取 published_revision 快照 + Delta 链感知 + 目录装配）。
pub async fn freeze_snapshot(
    storage: &PgStorage,
    wf: &WorkflowRow,
) -> Result<WorkflowSnapshot, StorageError> {
    let effective_wf = if let Some(pub_rev) = wf.published_revision
        && pub_rev != wf.current_revision
        && let Some(rev_row) = storage.workflows().get_revision(wf.id, pub_rev).await?
    {
        WorkflowRow {
            source_toml: rev_row.source_toml,
            resolved_ir: rev_row.resolved_ir,
            ..wf.clone()
        }
    } else {
        wf.clone()
    };
    let ir = resolve_workflow_ir(storage, effective_wf.project_id, &effective_wf).await?;
    let specs = load_catalog_specs(&storage.catalog(), effective_wf.project_id).await?;
    Ok(assemble_snapshot(ir, specs, Utc::now()))
}

/// 扩展预检：校验 IR 引用的角色/技能/MCP/规则/凭据/常驻沙箱/仓库是否就绪。
///
/// harness 清单由调用方注入（flow-storage 不依赖 flow-harness）；
/// 系统身份路径（无 user_id）不做凭据可见性裁决，返回 `None` 报告由调用方定夺。
pub async fn extended_preflight(
    storage: &PgStorage,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    ir: &WorkflowIr,
    available_harnesses: &BTreeSet<String>,
) -> Result<PreflightReport, StorageError> {
    let specs = load_catalog_specs(&storage.catalog(), project_id).await?;
    let mut available_roles = BTreeSet::new();
    let mut role_skills = BTreeMap::new();
    let mut role_mcps = BTreeMap::new();
    let mut role_rules = BTreeMap::new();
    let mut role_default_harnesses = BTreeMap::new();
    for (key, spec) in &specs.roles {
        available_roles.insert(key.clone());
        role_skills.insert(key.clone(), spec.skills.clone());
        role_mcps.insert(key.clone(), spec.mcp_servers.clone());
        role_rules.insert(key.clone(), spec.rules.clone());
        if let Some(h) = spec
            .default_harness
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            role_default_harnesses.insert(key.clone(), h.to_string());
        }
    }
    let available_skills: BTreeSet<String> = specs.skills.keys().cloned().collect();
    let available_mcps: BTreeSet<String> = specs.mcp_servers.keys().cloned().collect();
    let available_rules: BTreeSet<String> = specs.rules.keys().cloned().collect();
    let available_creds: BTreeSet<String> = match user_id {
        Some(uid) => storage
            .credentials()
            .list_visible_for_user(uid, project_id)
            .await?
            .into_iter()
            .map(|c| c.name)
            .collect(),
        None => BTreeSet::new(),
    };
    let available_sandboxes = storage
        .sandboxes()
        .list_visible_persistent_keys(project_id)
        .await?;
    let available_repos = if let Some(pid) = project_id {
        let mut set = BTreeSet::new();
        for repo in storage.repositories().list_for_project(pid).await? {
            set.insert(repo.id.to_string());
            set.insert(repo.name);
        }
        Some(set)
    } else {
        None
    };

    let mut report = flow_domain::run_preflight_extended(flow_domain::ExtendedPreflightInput {
        ir,
        available_roles: &available_roles,
        role_skills: &role_skills,
        role_mcps: &role_mcps,
        role_rules: &role_rules,
        role_default_harnesses: Some(&role_default_harnesses),
        available_skills: &available_skills,
        available_mcps: &available_mcps,
        available_rules: &available_rules,
        available_harnesses,
        available_credentials: &available_creds,
        available_persistent_sandboxes: Some(&available_sandboxes),
        available_repositories: available_repos.as_ref(),
    });
    let tool_issues =
        flow_domain::check_toolhub_preflight(ir, &specs.toolhub_tools, &available_creds);
    if !tool_issues.is_empty() {
        report.issues.extend(tool_issues);
        report.ready = !report.issues.iter().any(|i| i.severity == "error");
    }
    Ok(report)
}

/// 统一启动请求：各触发口（HTTP/端点/webhook/定时/子流/worker）只需按各自
/// 寻址方式查到 `WorkflowRow` 后装配本请求。
pub struct LaunchRequest {
    pub workflow: WorkflowRow,
    pub inputs: serde_json::Value,
    pub variables: serde_json::Value,
    pub parent_run_id: Option<Uuid>,
    pub triggered_by: Option<Uuid>,
    /// 有明确触发者身份时启用扩展预检（None = 系统身份路径，保持旧行为）。
    pub preflight_user: Option<Uuid>,
    /// 预检所需的 harness 清单（随 `preflight_user` 一起注入）。
    pub available_harnesses: Option<BTreeSet<String>>,
    pub repository_id: Option<Uuid>,
    pub base_branch: Option<String>,
    pub work_branch: Option<String>,
    pub issue_id: Option<Uuid>,
    pub sandbox_overrides: Option<serde_json::Value>,
}

/// 统一启动入口：冻结 → 预检 → 分支校验 → 原子落库 → 广播 → 审计。
pub async fn launch_run(
    storage: &PgStorage,
    req: LaunchRequest,
) -> Result<crate::repos::runs::RunRow, StorageError> {
    let wf = &req.workflow;

    // 分支名校验统一前置（此前仅 HTTP 路径有）。
    for branch in [&req.base_branch, &req.work_branch].into_iter().flatten() {
        let trimmed = branch.trim();
        if !trimmed.is_empty() {
            validate_branch_name(trimmed).map_err(StorageError::InvalidInput)?;
        }
    }

    let snapshot = freeze_snapshot(storage, wf).await?;
    if let (Some(uid), Some(harnesses)) = (&req.preflight_user, &req.available_harnesses) {
        let report = extended_preflight(
            storage,
            Some(*uid),
            wf.project_id,
            &snapshot.workflow,
            harnesses,
        )
        .await?;
        if !report.ready {
            return Err(StorageError::InvalidInput(format!(
                "启动前预检未通过: {}",
                serde_json::to_string(&report.issues).unwrap_or_default()
            )));
        }
    }

    let inputs = if req.inputs.is_object() {
        req.inputs
    } else {
        serde_json::json!({})
    };
    let rev = wf.published_revision.unwrap_or(wf.current_revision);
    let snap_json = serde_json::to_value(&snapshot)
        .map_err(|e| StorageError::Backend(format!("序列化快照失败: {e}")))?;

    // 单语句原子落库 Run 与 Git/Issue/沙箱覆写字段，消除 Worker 认领半初始化 Run 的竞态窗口。
    let final_run = storage
        .runs()
        .create_run_complete(
            wf.project_id,
            wf.id,
            rev,
            req.parent_run_id,
            req.triggered_by,
            snap_json,
            inputs,
            req.variables,
            req.repository_id,
            req.base_branch.as_deref(),
            req.work_branch.as_deref(),
            req.issue_id,
            req.sandbox_overrides.as_ref(),
        )
        .await?;

    // 计算并保存路由角色指纹（供 fork/重放前拦截静默角色漂移）。
    let role_defs: BTreeMap<String, String> = snapshot
        .roles
        .iter()
        .filter_map(|(k, v)| serde_json::to_string(v).ok().map(|s| (k.clone(), s)))
        .collect();
    let role_fps = flow_domain::compute_routing_role_fingerprints(&snapshot.workflow, &role_defs);
    if !role_fps.is_empty() {
        let fps_val = serde_json::to_value(&role_fps).unwrap_or_else(|_| serde_json::json!({}));
        if let Err(err) = storage
            .handoff_jobs()
            .save_run_role_fingerprints(final_run.id, &fps_val)
            .await
        {
            tracing::warn!(run_id = %final_run.id, error = %err, "保存路由角色指纹失败");
        }
    }

    if let Err(err) = storage.event_bus().notify_run_queued().await {
        tracing::warn!(run_id = %final_run.id, error = %err, "广播 run_queued 通知失败");
    }
    if let Err(err) = storage
        .ops()
        .record_audit(
            req.triggered_by,
            wf.project_id,
            "run.triggered",
            "run",
            &final_run.id.to_string(),
            serde_json::json!({ "workflow_key": wf.key, "revision": rev }),
        )
        .await
    {
        tracing::warn!(run_id = %final_run.id, error = %err, "记录 run.triggered 审计日志失败");
    }
    Ok(final_run)
}
