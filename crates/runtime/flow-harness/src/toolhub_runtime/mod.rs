#![deny(warnings)]
//! 内置 ToolHub 五形态工具统一运行时调度器。
//!
//! 支持：
//! - `script`：受控沙箱 Python / Shell / Node 脚本（JSON stdin → stdout）
//! - `http_template`：严格模式 Jinja2 HTTP 封装 + SSRF / 域名白名单校验
//! - `composite`：多工具子步骤编排 + 严格模式 Jinja2 动态内容组装器
//! - `mcp_adapter`：桥接平台已注册的 MCP Server 远端工具
//! - `wasm`：消费上游只读 `zhuye_wasm::WasmTool` 进程内安全执行 `.wasm` 组件

pub mod bridge;
pub mod composite;
pub mod http;
pub mod script;
pub mod wasm;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use flow_protocol::{McpServerSpec, ToolHubSpec, ToolRuntimeSpec, ToolTestCase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

/// ToolHub 单次调用的运行时上下文。
#[derive(Clone)]
pub struct ToolHubExecContext {
    pub workspace_dir: PathBuf,
    pub scratch_dir: PathBuf,
    pub env: BTreeMap<String, String>,
    pub docker_container: Option<String>,
    pub available_tools: BTreeMap<String, ToolHubSpec>,
    pub available_mcps: BTreeMap<String, McpServerSpec>,
    /// 本地产物卷根目录（用于解析 `local://` 形式的 `.wasm` 产物 URI）。
    pub artifact_root_dir: Option<PathBuf>,
    pub cancel: CancellationToken,
    pub depth: u8,
}

/// ToolHub 工具标准化执行结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolHubExecResult {
    pub ok: bool,
    pub output_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_json: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ToolHubExecResult {
    /// 构造失败结果。
    pub fn err(msg: impl Into<String>, duration_ms: u64) -> Self {
        let m = msg.into();
        Self {
            ok: false,
            output_text: m.clone(),
            output_json: None,
            stderr: None,
            duration_ms,
            error: Some(m),
        }
    }
}

/// 统一执行任意五形态 [`ToolHubSpec`] 工具。
pub fn execute_toolhub_spec<'a>(
    spec: &'a ToolHubSpec,
    input: Value,
    ctx: &'a ToolHubExecContext,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ToolHubExecResult> + Send + 'a>> {
    Box::pin(async move {
        let started = Instant::now();
        if ctx.cancel.is_cancelled() {
            return ToolHubExecResult::err("工具执行已取消", 0);
        }
        let norm_input = if input.is_object() { input } else { json!({}) };
        match &spec.runtime {
            ToolRuntimeSpec::Script {
                language,
                entrypoint_code,
                files,
                timeout_secs,
            } => {
                script::execute_script(
                    &spec.key,
                    *language,
                    entrypoint_code,
                    files,
                    &spec.required_secrets,
                    Duration::from_secs((*timeout_secs).clamp(1, 300)),
                    &norm_input,
                    ctx,
                )
                .await
            }
            ToolRuntimeSpec::HttpTemplate {
                method,
                url_template,
                headers_template,
                body_template,
                response_pointer,
                timeout_secs,
            } => {
                http::execute_http_template(
                    method,
                    url_template,
                    headers_template,
                    body_template.as_ref(),
                    response_pointer.as_deref(),
                    &spec.allowed_domains,
                    &spec.required_secrets,
                    Duration::from_secs((*timeout_secs).clamp(1, 180)),
                    &norm_input,
                    ctx,
                )
                .await
            }
            ToolRuntimeSpec::Composite {
                steps,
                output_template,
            } => {
                composite::execute_composite(&spec.key, steps, output_template, &norm_input, ctx)
                    .await
            }
            ToolRuntimeSpec::McpAdapter {
                mcp_server_key,
                remote_tool_name,
            } => {
                execute_mcp_adapter(mcp_server_key, remote_tool_name, norm_input, ctx, started)
                    .await
            }
            ToolRuntimeSpec::Wasm {
                artifact_uri,
                sha256,
                signature_hex,
                config_json,
                timeout_secs,
            } => {
                wasm::execute_wasm(
                    &spec.key,
                    artifact_uri,
                    sha256,
                    signature_hex.as_deref(),
                    config_json.as_deref(),
                    &spec.allowed_domains,
                    Duration::from_secs((*timeout_secs).clamp(1, 300)),
                    norm_input,
                    ctx,
                )
                .await
            }
        }
    })
}

async fn execute_mcp_adapter(
    mcp_server_key: &str,
    remote_tool_name: &str,
    input: Value,
    ctx: &ToolHubExecContext,
    started: Instant,
) -> ToolHubExecResult {
    let Some(mcp_spec) = ctx.available_mcps.get(mcp_server_key) else {
        return ToolHubExecResult::err(
            format!("McpAdapter 绑定的 MCP Server `{mcp_server_key}` 未在快照中注册"),
            started.elapsed().as_millis() as u64,
        );
    };
    let tools = crate::mcp_bridge::build_tools_for_servers_in_context(
        std::slice::from_ref(mcp_spec),
        &ctx.env,
        ctx.docker_container.as_deref(),
    )
    .await;
    let suffix = format!("__{}", remote_tool_name.replace(['-', '.'], "_"));
    let Some(target) = tools
        .into_iter()
        .find(|t| t.name().ends_with(&suffix) || t.name() == remote_tool_name)
    else {
        return ToolHubExecResult::err(
            format!("MCP Server `{mcp_server_key}` 未暴露工具 `{remote_tool_name}`"),
            started.elapsed().as_millis() as u64,
        );
    };
    let mut tctx = zhuye_tools::ToolContext::for_workspace(&ctx.workspace_dir);
    tctx.cancel = ctx.cancel.clone();
    match target.execute(tctx, input).await {
        Ok(out) => {
            let text = out
                .content
                .into_iter()
                .filter_map(|b| match b {
                    zhuye_protocol::ContentBlock::Text { text } => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let parsed_json = serde_json::from_str::<Value>(text.trim()).ok();
            ToolHubExecResult {
                ok: !out.is_error,
                output_text: text.clone(),
                output_json: parsed_json,
                stderr: None,
                duration_ms: started.elapsed().as_millis() as u64,
                error: if out.is_error { Some(text) } else { None },
            }
        }
        Err(err) => ToolHubExecResult::err(
            format!("调用 MCP 工具失败: {err}"),
            started.elapsed().as_millis() as u64,
        ),
    }
}

/// 校验 JSON 子集包含关系（供确定性测试用例断言使用）。
pub fn json_contains_subset(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(am), Value::Object(em)) => em
            .iter()
            .all(|(k, ev)| am.get(k).is_some_and(|av| json_contains_subset(av, ev))),
        (Value::Array(aa), Value::Array(ea)) => ea
            .iter()
            .all(|ev| aa.iter().any(|av| json_contains_subset(av, ev))),
        _ => actual == expected,
    }
}

/// 按 [`ToolTestCase`] 断言校验单次工具执行结果。
pub fn verify_test_case_expectation(
    case: &ToolTestCase,
    result: &ToolHubExecResult,
) -> Result<(), String> {
    if result.ok != case.expect_ok {
        return Err(format!(
            "用例 `{}` 预期 ok={}，实际 ok={}（err={:?}）",
            case.name, case.expect_ok, result.ok, result.error
        ));
    }
    if let Some(expected_sub) = &case.expect_json_subset {
        let Some(actual_json) = &result.output_json else {
            return Err(format!(
                "用例 `{}` 预期输出为 JSON 且包含 {}，但实际输出不是合法 JSON: {}",
                case.name, expected_sub, result.output_text
            ));
        };
        if !json_contains_subset(actual_json, expected_sub) {
            return Err(format!(
                "用例 `{}` 输出 JSON 不满足子集断言：expected={}, actual={}",
                case.name, expected_sub, actual_json
            ));
        }
    }
    for needle in &case.expect_text_contains {
        if !result.output_text.contains(needle.as_str()) {
            return Err(format!(
                "用例 `{}` 输出未包含预期文本 `{needle}`",
                case.name
            ));
        }
    }
    Ok(())
}

/// 将 `local://` 或相对路径解析为宿主机可读文件路径（严格阻断路径穿越）。
pub(crate) fn resolve_artifact_path(
    uri_or_rel: &str,
    workspace_dir: &Path,
    artifact_root_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let trimmed = uri_or_rel.trim();
    if let Some(rest) = trimmed.strip_prefix("local://") {
        let root = artifact_root_dir
            .ok_or_else(|| "未配置 artifact_root_dir，无法解析 local:// WASM 产物".to_string())?;
        let clean = flow_domain::validate_workspace_rel_path(rest, false)
            .map_err(|e| format!("非法 local:// 产物路径: {e}"))?;
        return Ok(root.join(clean));
    }
    let clean = flow_domain::validate_workspace_rel_path(trimmed, false)
        .map_err(|e| format!("非法工作区产物路径 `{trimmed}`: {e}"))?;
    Ok(workspace_dir.join(clean))
}
