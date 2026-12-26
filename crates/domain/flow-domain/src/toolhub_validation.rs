//! ToolHub 工具静态校验、安全基线扫描、动态能力扩展守卫与绑定展开（纯无 IO 领域逻辑）。

use std::collections::{BTreeMap, BTreeSet};

use flow_protocol::{
    AgentRoleSpec, CapabilityExtensionPolicy, CapabilityRequestPayload, NodeKind, PreflightIssue,
    ToolHubGovernancePolicy, ToolHubSpec, ToolRuntimeKind, ToolRuntimeSpec, WorkflowIr,
};
use minijinja::{Environment, UndefinedBehavior};

use crate::sandbox_policy::validate_allowed_domain;

/// `Composite` 组合工具允许的最大嵌套深度（防止循环引用导致无限递归）。
pub const MAX_COMPOSITE_TOOL_DEPTH: u8 = 4;

/// 保留宿主工具名称，严禁被用户注册的 ToolHub 工具覆盖或冒名。
pub const RESERVED_HOST_TOOL_NAMES: &[&str] = &[
    "submit_gate_result",
    "workflow_get_var",
    "submit_manager_decision",
    "toolhub_search",
    "request_capability_extension",
];

/// 运行期标记当前 Run 属于造工具工作流本身的防递归变量键。
pub const CAPABILITY_FORGE_GUARD_VAR: &str = "_is_capability_forge";

/// 校验 ToolHub 工具唯一键格式（小写字母开头，仅含 `a-z` / `0-9` / `-` / `_`，长度 2..=64）。
pub fn validate_tool_key(key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.len() < 2 || trimmed.len() > 64 {
        return Err("工具 key 长度必须在 2 到 64 个字符之间".to_string());
    }
    let mut chars = trimmed.chars();
    let first = chars.next().unwrap_or_default();
    if !first.is_ascii_lowercase() {
        return Err(format!("工具 key `{trimmed}` 必须以小写英文字母开头"));
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err(format!(
            "工具 key `{trimmed}` 仅允许包含小写字母、数字、`-` 与 `_`"
        ));
    }
    if RESERVED_HOST_TOOL_NAMES.contains(&trimmed) {
        return Err(format!("工具 key `{trimmed}` 与平台保留宿主工具名冲突"));
    }
    Ok(())
}

/// 校验轻量语义化版本号（`major.minor.patch`，可选 `-prerelease`）。
pub fn validate_semver(version: &str) -> Result<(), String> {
    let trimmed = version.trim();
    let core = trimmed.split('-').next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!(
            "工具版本号 `{trimmed}` 必须符合 SemVer 格式（例如 1.0.0）"
        ));
    }
    Ok(())
}

/// 预编译严格模式 Jinja2 模板，阻断语法错误进入 ToolHub。
fn validate_strict_jinja_template(label: &str, tpl: &str) -> Result<(), String> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.add_template(label, tpl)
        .map_err(|e| format!("模板 `{label}` 语法无效: {e}"))
}

/// 扫描源码中明显的硬编码密钥字面量或高危宿主机越界访问模式。
fn scan_static_security_patterns(label: &str, content: &str, errors: &mut Vec<String>) {
    // 阻断典型明文云厂商/模型 API Key 字面量直接硬编码进工具脚本。
    const SECRET_PREFIXES: &[&str] = &[
        "sk-ant-",
        "sk-proj-",
        "ghp_",
        "gho_",
        "AKIA",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
    ];
    for prefix in SECRET_PREFIXES {
        if content.contains(prefix) {
            errors.push(format!(
                "{label} 疑似包含硬编码凭据字面量（命中 `{prefix}`），请改用 required_secrets 与环境变量注入"
            ));
        }
    }
    // 阻断明显尝试读取宿主机 Docker Socket 或敏感系统口令文件的脚本代码。
    const FORBIDDEN_PATHS: &[&str] = &["/var/run/docker.sock", "/etc/shadow", "/proc/1/environ"];
    for path in FORBIDDEN_PATHS {
        if content.contains(path) {
            errors.push(format!(
                "{label} 包含禁止访问的敏感路径 `{path}`，违反沙箱隔离红线"
            ));
        }
    }
}

/// 对 `ToolHubSpec` 执行完整静态契约校验与安全基线扫描。
///
/// 通过时返回已通过的安全检查条目清单；失败时返回全部阻断错误列表。
pub fn validate_toolhub_spec(
    spec: &ToolHubSpec,
    policy: Option<&ToolHubGovernancePolicy>,
) -> Result<Vec<String>, Vec<String>> {
    let mut errors = Vec::new();
    let mut checks = Vec::new();

    if let Err(e) = validate_tool_key(&spec.key) {
        errors.push(e);
    } else {
        checks.push("key_format_ok".to_string());
    }
    if spec.name.trim().is_empty() {
        errors.push("工具展示名称 name 不能为空".to_string());
    }
    if let Err(e) = validate_semver(&spec.version) {
        errors.push(e);
    } else {
        checks.push("semver_ok".to_string());
    }

    // 入参 Schema 必须为 object 类型，确保主流 LLM Function Calling 兼容。
    if !spec.input_schema.is_object()
        || spec.input_schema.get("type").and_then(|v| v.as_str()) != Some("object")
    {
        errors.push("input_schema 必须是 type=\"object\" 的 JSON Schema 对象".to_string());
    } else {
        checks.push("input_schema_object_ok".to_string());
    }

    // 域名白名单格式校验 + 项目网络策略核对。
    if !spec.allowed_domains.is_empty() {
        if policy.is_some_and(|p| !p.allow_network_tools) {
            errors.push("当前项目 ToolHub 治理策略禁止注册声明外网域名的工具".to_string());
        }
        for domain in &spec.allowed_domains {
            if let Err(e) = validate_allowed_domain(domain) {
                errors.push(format!("非法出站域名白名单 `{domain}`: {e}"));
            }
        }
        checks.push("allowed_domains_validated".to_string());
    }

    match &spec.runtime {
        ToolRuntimeSpec::Script {
            entrypoint_code,
            files,
            timeout_secs,
            ..
        } => {
            if entrypoint_code.trim().is_empty() {
                errors.push("Script 工具的 entrypoint_code 不能为空".to_string());
            }
            if *timeout_secs == 0 || *timeout_secs > 300 {
                errors.push("Script 工具 timeout_secs 必须在 1..=300 秒范围内".to_string());
            }
            scan_static_security_patterns("entrypoint_code", entrypoint_code, &mut errors);
            for (rel, body) in files {
                if let Err(e) = crate::git_repo::validate_workspace_rel_path(rel, false) {
                    errors.push(format!("附带文件路径 `{rel}` 非法: {e}"));
                }
                scan_static_security_patterns(&format!("file:{rel}"), body, &mut errors);
            }
            checks.push("script_static_security_ok".to_string());
        }
        ToolRuntimeSpec::HttpTemplate {
            method,
            url_template,
            headers_template,
            body_template,
            timeout_secs,
            ..
        } => {
            if policy.is_some_and(|p| !p.allow_network_tools) {
                errors.push("当前项目 ToolHub 治理策略禁止注册 HTTP 网络工具".to_string());
            }
            let m = method.trim().to_ascii_uppercase();
            if !matches!(m.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
                errors.push(format!("HttpTemplate 不支持的 HTTP 方法 `{method}`"));
            }
            if url_template.trim().is_empty() {
                errors.push("HttpTemplate 的 url_template 不能为空".to_string());
            } else if let Err(e) = validate_strict_jinja_template("url_template", url_template) {
                errors.push(e);
            }
            scan_static_security_patterns("url_template", url_template, &mut errors);
            for (hk, hv) in headers_template {
                if let Err(e) = validate_strict_jinja_template(&format!("header:{hk}"), hv) {
                    errors.push(e);
                }
                scan_static_security_patterns(&format!("header:{hk}"), hv, &mut errors);
            }
            if let Some(body) = body_template {
                let raw = serde_json::to_string(body).unwrap_or_default();
                scan_static_security_patterns("body_template", &raw, &mut errors);
            }
            if *timeout_secs == 0 || *timeout_secs > 180 {
                errors.push("HttpTemplate timeout_secs 必须在 1..=180 秒范围内".to_string());
            }
            checks.push("http_template_validated".to_string());
        }
        ToolRuntimeSpec::Composite {
            steps,
            output_template,
        } => {
            if output_template.trim().is_empty() {
                errors.push("Composite 工具的 output_template 不能为空".to_string());
            } else if let Err(e) =
                validate_strict_jinja_template("output_template", output_template)
            {
                errors.push(e);
            }
            if steps.len() > 16 {
                errors.push("Composite 工具步骤数量不能超过 16 步".to_string());
            }
            let mut step_ids = BTreeSet::new();
            for st in steps {
                if st.id.trim().is_empty() {
                    errors.push("Composite 步骤 id 不能为空".to_string());
                } else if !step_ids.insert(st.id.clone()) {
                    errors.push(format!("Composite 步骤 id `{}` 重复", st.id));
                }
                if st.tool_key.trim() == spec.key.trim() {
                    errors.push(format!(
                        "Composite 工具 `{}` 禁止直接自引用造成递归死循环",
                        spec.key
                    ));
                }
            }
            checks.push("composite_template_validated".to_string());
        }
        ToolRuntimeSpec::McpAdapter {
            mcp_server_key,
            remote_tool_name,
        } => {
            if mcp_server_key.trim().is_empty() || remote_tool_name.trim().is_empty() {
                errors
                    .push("McpAdapter 必须同时指定 mcp_server_key 与 remote_tool_name".to_string());
            }
            checks.push("mcp_adapter_binding_ok".to_string());
        }
        ToolRuntimeSpec::Wasm {
            artifact_uri,
            sha256,
            timeout_secs,
            ..
        } => {
            if policy.is_some_and(|p| !p.allow_wasm) {
                errors.push("当前项目 ToolHub 治理策略已禁用 WASM 组件工具".to_string());
            }
            if artifact_uri.trim().is_empty() {
                errors.push("WASM 工具必须指定 artifact_uri".to_string());
            }
            let hash = sha256.trim();
            if hash.len() != 64 || !hash.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
                errors.push("WASM 工具 sha256 必须是 64 位小写十六进制摘要".to_string());
            }
            if *timeout_secs == 0 || *timeout_secs > 300 {
                errors.push("WASM 工具 timeout_secs 必须在 1..=300 秒范围内".to_string());
            }
            checks.push("wasm_integrity_contract_ok".to_string());
        }
    }

    if errors.is_empty() {
        Ok(checks)
    } else {
        Err(errors)
    }
}

/// 动态能力扩展守卫校验输入。
pub struct CapabilityGuardInput<'a> {
    pub policy: &'a CapabilityExtensionPolicy,
    pub governance: &'a ToolHubGovernancePolicy,
    pub request: &'a CapabilityRequestPayload,
    pub is_forge_run: bool,
    pub existing_requests_in_run: u32,
    pub published_tool_keys: &'a BTreeSet<String>,
}

/// 动态能力扩展守卫裁决。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityGuardOutcome {
    /// 允许触发独立造工具工作流。
    AllowForge,
    /// ToolHub 已有现成工具，直接热挂载复用，无需重复研发。
    ReuseExisting { tool_key: String },
    /// 命中安全/防递归/预算守卫拒绝执行。
    Reject(String),
}

/// 评估一次运行期动态能力扩展请求是否放行、直接复用或拒绝。
pub fn evaluate_capability_request_guard(
    input: &CapabilityGuardInput<'_>,
) -> CapabilityGuardOutcome {
    if input.is_forge_run {
        return CapabilityGuardOutcome::Reject(
            "防递归守卫：造工具工作流自身禁止再次嵌套触发动态能力扩展".to_string(),
        );
    }
    if !input.policy.enabled {
        return CapabilityGuardOutcome::Reject(
            "当前工作流/节点未启用动态能力扩展策略（capability_policy.enabled = false）"
                .to_string(),
        );
    }
    if input.request.title.trim().is_empty() || input.request.problem_statement.trim().is_empty() {
        return CapabilityGuardOutcome::Reject(
            "能力扩展请求必须提供非空的 title 与 problem_statement".to_string(),
        );
    }
    if let Some(reuse_key) = input
        .request
        .reuse_existing_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if input.published_tool_keys.contains(reuse_key) {
            return CapabilityGuardOutcome::ReuseExisting {
                tool_key: reuse_key.to_string(),
            };
        }
        return CapabilityGuardOutcome::Reject(format!(
            "指定复用的 ToolHub 工具 `{reuse_key}` 不存在或尚未发布"
        ));
    }
    if let Some(desired) = input
        .request
        .desired_tool_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Err(err) = validate_tool_key(desired) {
            return CapabilityGuardOutcome::Reject(err);
        }
        if input.published_tool_keys.contains(desired) {
            return CapabilityGuardOutcome::ReuseExisting {
                tool_key: desired.to_string(),
            };
        }
    }
    if input.request.suggested_runtime == Some(ToolRuntimeKind::Wasm)
        && !input.governance.allow_wasm
    {
        return CapabilityGuardOutcome::Reject(
            "项目治理策略已禁用 WASM 工具，请改选 script / composite / http_template".to_string(),
        );
    }
    if input.existing_requests_in_run >= input.policy.max_requests_per_run.max(1) {
        return CapabilityGuardOutcome::Reject(format!(
            "单次 Run 触发动态能力扩展次数已达上限（{}/{}）",
            input.existing_requests_in_run,
            input.policy.max_requests_per_run.max(1)
        ));
    }
    CapabilityGuardOutcome::AllowForge
}

/// 解析单个 Agent 节点最终应挂载的 ToolHub 工具清单（合并 Role 绑定、Node 绑定与动态热挂载清单）。
pub fn resolve_bound_toolhub_specs(
    snapshot_tools: &BTreeMap<String, ToolHubSpec>,
    role: Option<&AgentRoleSpec>,
    node_selectors: &[String],
    dynamic_keys: &[String],
) -> Vec<ToolHubSpec> {
    let mut selected_keys = BTreeSet::new();
    let all_selectors = role
        .into_iter()
        .flat_map(|r| r.toolhub_tools.iter())
        .chain(node_selectors.iter())
        .chain(dynamic_keys.iter());

    for raw in all_selectors {
        let sel = raw.trim();
        if sel.is_empty() {
            continue;
        }
        if sel == "*" {
            for k in snapshot_tools.keys() {
                selected_keys.insert(k.clone());
            }
        } else if let Some(tag) = sel.strip_prefix("tag:") {
            let t = tag.trim();
            for (k, spec) in snapshot_tools {
                if spec.tags.iter().any(|st| st.eq_ignore_ascii_case(t)) {
                    selected_keys.insert(k.clone());
                }
            }
        } else {
            // 支持 `key@version` 版本锁定语法，按 key 定位冻结快照条目。
            let base_key = sel.split('@').next().unwrap_or(sel).trim();
            if snapshot_tools.contains_key(base_key) {
                selected_keys.insert(base_key.to_string());
            }
        }
    }

    selected_keys
        .into_iter()
        .filter_map(|k| snapshot_tools.get(&k).cloned())
        .collect()
}

/// 预检工作流显式引用的 ToolHub 工具与凭据是否就绪（不阻断动态按需扩展，仅核查静态显式绑定）。
pub fn check_toolhub_preflight(
    ir: &WorkflowIr,
    available_tools: &BTreeMap<String, ToolHubSpec>,
    available_credentials: &BTreeSet<String>,
) -> Vec<PreflightIssue> {
    let mut issues = Vec::new();
    for node in ir
        .nodes
        .iter()
        .chain(ir.finally_nodes.iter())
        .filter(|n| n.enabled)
    {
        match &node.kind {
            NodeKind::Task { executor } if executor == "toolhub" => {
                if let Some(key) = node
                    .config
                    .get("tool_key")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains("{{"))
                {
                    if let Some(spec) = available_tools.get(key) {
                        for sec in &spec.required_secrets {
                            if !available_credentials.contains(sec) {
                                issues.push(PreflightIssue {
                                    severity: "warning".to_string(),
                                    key: sec.clone(),
                                    node_id: Some(node.id.clone()),
                                    message: format!(
                                        "ToolHub 工具 '{key}' 声明的凭据 '{sec}' 未在当前可用凭据中命中"
                                    ),
                                });
                            }
                        }
                    } else {
                        issues.push(PreflightIssue {
                            severity: "error".to_string(),
                            key: key.to_string(),
                            node_id: Some(node.id.clone()),
                            message: format!(
                                "节点 '{}' 引用的 ToolHub 工具 '{key}' 未在项目/平台目录中发布",
                                node.id
                            ),
                        });
                    }
                }
            }
            NodeKind::Agent { toolhub_tools, .. } => {
                for sel in toolhub_tools {
                    let s = sel.trim();
                    if s.is_empty() || s == "*" || s.starts_with("tag:") {
                        continue;
                    }
                    let key = s.split('@').next().unwrap_or(s).trim();
                    if !available_tools.contains_key(key) {
                        issues.push(PreflightIssue {
                            severity: "warning".to_string(),
                            key: key.to_string(),
                            node_id: Some(node.id.clone()),
                            message: format!(
                                "Agent 节点 '{}' 显式引用的 ToolHub 工具 '{key}' 尚未发布",
                                node.id
                            ),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    issues
}
