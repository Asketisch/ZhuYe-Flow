//! 基于声明式 [`CustomHarnessSpec`] 的通用外部 CLI 适配器。
//!
//! 允许团队无需修改 Rust 代码，通过配置（如 `ZHUYE_FLOW_CUSTOM_HARNESSES_JSON` 或注册 API）
//! 接入任意支持命令行/stdin/JSONL 的第三方或自研 Coding Agent CLI。

use async_trait::async_trait;
use flow_protocol::CustomHarnessSpec;
use serde_json::{Map, json};

use crate::external::parsers::StreamParserKind;
use crate::external::providers::{
    PreparedInvocation, ProviderInvokeContext, build_gate_mcp_args, build_standard_mcp_map,
    resolve_scoped_mcp_env, serialize_codex_mcp_toml,
};
use crate::external::{check_binary_available, execute_prepared_cli};
use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

/// 通用自定义外部 CLI Harness 适配器。
#[derive(Debug, Clone)]
pub struct CustomCliHarness {
    spec: CustomHarnessSpec,
}

impl CustomCliHarness {
    /// 基于声明式规格构造自定义 CLI 适配器。
    pub fn new(spec: CustomHarnessSpec) -> Self {
        Self { spec }
    }

    /// 获取底层规格引用。
    pub fn spec(&self) -> &CustomHarnessSpec {
        &self.spec
    }

    fn prepare_invocation(
        &self,
        ctx: &ProviderInvokeContext<'_>,
        workspace_runtime: &str,
    ) -> Result<PreparedInvocation, HarnessError> {
        let mcp_args = build_gate_mcp_args(
            ctx.gate_file_runtime,
            ctx.vars_file_runtime,
            ctx.manager_decision_file_runtime,
        );
        let gate_cmd = ctx.gate_mcp_bin.to_string_lossy().into_owned();
        let mcp_cfg_runtime =
            materialize_custom_mcp(&self.spec.mcp_config_mode, ctx, &gate_cmd, &mcp_args)?;

        let prompt_mode = self.spec.prompt_mode.trim().to_ascii_lowercase();
        let prompt_placeholder = if prompt_mode == "file" {
            let prompt_host = ctx.host_isolated_home.join("prompt.txt");
            std::fs::write(&prompt_host, ctx.prompt.as_bytes())?;
            format!(
                "{}/prompt.txt",
                ctx.runtime_isolated_home.trim_end_matches('/')
            )
        } else {
            ctx.prompt.to_string()
        };

        let mut args = Vec::new();
        for tmpl in &self.spec.args_template {
            let rendered = tmpl
                .replace("{{prompt}}", &prompt_placeholder)
                .replace("{{model}}", ctx.model.unwrap_or(""))
                .replace("{{effort}}", ctx.effort.unwrap_or(""))
                .replace("{{mcp_config}}", mcp_cfg_runtime.as_deref().unwrap_or(""))
                .replace("{{workspace}}", workspace_runtime)
                .replace("{{resume_session_id}}", ctx.resume_session_id.unwrap_or(""));
            if !rendered.is_empty() {
                args.push(rendered);
            }
        }
        if ctx.readonly
            && let Some(flag) = self
                .spec
                .readonly_flag
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        {
            args.push(flag.to_string());
        }
        if let Some(m) = ctx.model.filter(|s| !s.trim().is_empty())
            && let Some(flag) = self
                .spec
                .model_flag
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        {
            args.push(flag.to_string());
            args.push(m.to_string());
        }
        if let Some(ef) = ctx.effort.filter(|s| !s.trim().is_empty())
            && let Some(flag) = self
                .spec
                .effort_flag
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        {
            args.push(flag.to_string());
            args.push(ef.to_string());
        }
        if !ctx.extra_args.is_empty() {
            args.extend(ctx.extra_args.iter().cloned());
        }
        let stdin_payload = if prompt_mode == "stdin" {
            Some(ctx.prompt.to_string())
        } else {
            None
        };
        Ok(PreparedInvocation {
            args,
            stdin_payload,
        })
    }
}

fn materialize_custom_mcp(
    mode: &str,
    ctx: &ProviderInvokeContext<'_>,
    gate_cmd: &str,
    mcp_args: &[String],
) -> Result<Option<String>, HarnessError> {
    let base_runtime = ctx.runtime_isolated_home.trim_end_matches('/');
    match mode.trim().to_ascii_lowercase().as_str() {
        "none" => Ok(None),
        "codex_toml" => {
            let dir = ctx.host_isolated_home.join(".codex");
            std::fs::create_dir_all(&dir)?;
            let body =
                serialize_codex_mcp_toml(gate_cmd, mcp_args, ctx.mcp_servers, ctx.extra_env)?;
            std::fs::write(dir.join("config.toml"), body)?;
            Ok(Some(format!("{base_runtime}/.codex/config.toml")))
        }
        "opencode_json" => {
            let dir = ctx.host_isolated_home.join(".config").join("opencode");
            std::fs::create_dir_all(&dir)?;
            let mut oc_mcp = Map::new();
            let mut gate_arr = vec![gate_cmd.to_string()];
            gate_arr.extend(mcp_args.iter().cloned());
            oc_mcp.insert(
                "zhuye_flow_gate".to_string(),
                json!({ "type": "local", "command": gate_arr }),
            );
            for srv in ctx.mcp_servers {
                match &srv.transport {
                    flow_protocol::McpTransport::Stdio { command, args, env } => {
                        let mut cmd_arr = vec![command.clone()];
                        cmd_arr.extend(args.clone());
                        let scoped = resolve_scoped_mcp_env(env, ctx.extra_env);
                        oc_mcp.insert(
                            srv.key.clone(),
                            json!({ "type": "local", "command": cmd_arr, "environment": scoped }),
                        );
                    }
                    flow_protocol::McpTransport::StreamableHttp { url, headers } => {
                        oc_mcp.insert(
                            srv.key.clone(),
                            json!({ "type": "remote", "url": url, "headers": headers }),
                        );
                    }
                }
            }
            std::fs::write(
                dir.join("opencode.json"),
                serde_json::to_vec_pretty(&json!({ "mcp": oc_mcp })).unwrap_or_default(),
            )?;
            Ok(Some(format!(
                "{base_runtime}/.config/opencode/opencode.json"
            )))
        }
        _ => {
            let map = build_standard_mcp_map(gate_cmd, mcp_args, ctx.mcp_servers, ctx.extra_env);
            let path = ctx.host_isolated_home.join("mcp.json");
            std::fs::write(
                &path,
                serde_json::to_vec_pretty(&json!({ "mcpServers": map })).unwrap_or_default(),
            )?;
            Ok(Some(format!("{base_runtime}/mcp.json")))
        }
    }
}

#[async_trait]
impl AgentHarness for CustomCliHarness {
    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            id: self.spec.id.clone(),
            display_name: self.spec.display_name.clone(),
            in_process: false,
            supports_streaming: true,
            supports_mcp: !self.spec.mcp_config_mode.eq_ignore_ascii_case("none"),
            supports_hooks: true,
            supports_effort: self.spec.effort_flag.is_some(),
            supports_resume: self
                .spec
                .args_template
                .iter()
                .any(|a| a.contains("{{resume_session_id}}")),
            supports_readonly: self.spec.readonly_flag.is_some(),
            supports_tool_policy: false,
            required_env_keys: self.spec.required_env_keys.clone(),
        }
    }

    async fn health_check(&self) -> Result<(), HarnessError> {
        check_binary_available(&self.spec.binary).await
    }

    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
        let parser = StreamParserKind::from_name(&self.spec.stream_parser);
        let id = self.spec.id.clone();
        let display = self.spec.display_name.clone();
        let bin = self.spec.binary.clone();
        let spec_clone = self.clone();
        execute_prepared_cli(inv, &id, &display, &bin, parser, move |ctx, ws_runtime| {
            spec_clone.prepare_invocation(ctx, ws_runtime)
        })
        .await
    }
}

/// 从环境变量 `ZHUYE_FLOW_CUSTOM_HARNESSES_JSON` 加载声明式自定义外部 CLI 列表（解析失败记日志忽略）。
pub fn load_custom_harnesses_from_env() -> Vec<CustomHarnessSpec> {
    let Ok(raw) = std::env::var("ZHUYE_FLOW_CUSTOM_HARNESSES_JSON") else {
        return Vec::new();
    };
    if raw.trim().is_empty() {
        return Vec::new();
    }
    match serde_json::from_str::<Vec<CustomHarnessSpec>>(&raw) {
        Ok(list) => list
            .into_iter()
            .filter(|s| !s.id.trim().is_empty() && !s.binary.trim().is_empty())
            .collect(),
        Err(err) => {
            tracing::warn!(error = %err, "解析 ZHUYE_FLOW_CUSTOM_HARNESSES_JSON 失败，已忽略");
            Vec::new()
        }
    }
}
