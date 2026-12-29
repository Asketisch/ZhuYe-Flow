#![deny(warnings)]
//! 外部 Agent CLI Harness（Claude Code / Codex / Cursor / OpenCode / Gemini CLI / ACP / 自定义 CLI）。
//!
//! 为每次节点调用分配独立沙箱 `HOME` 并物化 `flow-gate-mcp` 本地桥接配置，
//! 通过 `ExternalStreamAccumulator` 将子进程流式输出去重归一化为标准 [`FlowEvent`] 流，
//! 精准提取 `session_id` / 用量统计，并执行角色 `session_start`/`stop` 钩子与门禁回收。

pub mod assets;
pub mod cli_compat;
pub mod custom;
pub mod parsers;
pub mod provider_extra;
pub mod providers;
pub mod sandbox;

use std::process::Stdio;

use async_trait::async_trait;
use flow_protocol::{GateDecision, GateResult};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use zhuye_sanitize::redact_string;

pub use custom::{CustomCliHarness, load_custom_harnesses_from_env};
pub use parsers::{ExternalStreamAccumulator, StreamParserKind};
pub use providers::ExternalProvider;

use crate::external::providers::{PreparedInvocation, ProviderInvokeContext};
use crate::external::sandbox::TempFileGuard;
use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

/// 通用外部 CLI Agent 适配器。
#[derive(Debug, Clone)]
pub struct ExternalCliHarness {
    provider: ExternalProvider,
}

impl ExternalCliHarness {
    /// 构造指定提供方的外部 CLI 适配器。
    pub fn new(provider: ExternalProvider) -> Self {
        Self { provider }
    }
}

/// 检查目标二进制是否存在于绝对路径或宿主机 `PATH`。
pub(crate) async fn check_binary_available(bin: &str) -> Result<(), HarnessError> {
    let path_obj = std::path::Path::new(bin);
    if path_obj.is_absolute() && path_obj.exists() {
        return Ok(());
    }
    let found = Command::new("which")
        .arg(bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());
    if found {
        Ok(())
    } else {
        Err(HarnessError::NotFound(format!(
            "外部 CLI `{bin}` 未在 PATH 中找到"
        )))
    }
}

#[async_trait]
impl AgentHarness for ExternalCliHarness {
    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            id: self.provider.id().to_string(),
            display_name: self.provider.display_name().to_string(),
            in_process: false,
            supports_streaming: true,
            supports_mcp: true,
            supports_hooks: true,
            supports_effort: self.provider.supports_effort(),
            supports_resume: self.provider.supports_resume(),
            supports_readonly: self.provider.supports_readonly(),
            supports_tool_policy: false,
            required_env_keys: self.provider.required_env_keys(),
        }
    }

    async fn health_check(&self) -> Result<(), HarnessError> {
        let bin = self.provider.default_binary();
        check_binary_available(&bin).await
    }

    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
        let provider = self.provider;
        let bin = provider.default_binary();
        execute_prepared_cli(
            inv,
            provider.id(),
            provider.display_name(),
            &bin,
            provider.stream_parser(),
            move |ctx, _ws_runtime| providers::prepare_provider_invocation(provider, ctx),
        )
        .await
    }
}

/// 外部 CLI（内建提供方与 `CustomCliHarness` 共用）的完整沙箱执行管线。
pub(crate) async fn execute_prepared_cli<F>(
    inv: HarnessInvocation,
    provider_id: &str,
    display_name: &str,
    bin: &str,
    parser: StreamParserKind,
    prepare_fn: F,
) -> Result<HarnessOutcome, HarnessError>
where
    F: FnOnce(&ProviderInvokeContext<'_>, &str) -> Result<PreparedInvocation, HarnessError>,
{
    if inv.cancel.is_cancelled() {
        return Err(HarnessError::Cancelled);
    }

    cli_compat::ensure_cli_not_blocked(provider_id, bin).await?;

    // 执行角色级 session_start 生命周期钩子（失败即阻断启动）
    crate::hook_runner::run_role_hooks(&inv, "session_start", &[]).await?;

    let isolated_home = inv.scratch_dir.join("isolated_home");
    let gate_file = inv.scratch_dir.join("gate_result.json");
    let vars_file = inv.scratch_dir.join("workflow_vars.json");
    let route_file = inv.scratch_dir.join("route.txt");
    tokio::fs::create_dir_all(isolated_home.join(".config")).await?;
    tokio::fs::create_dir_all(isolated_home.join(".local/share")).await?;
    tokio::fs::create_dir_all(isolated_home.join(".tmp")).await?;
    tokio::fs::create_dir_all(&inv.workspace_dir).await?;

    let vars_bytes = serde_json::to_vec_pretty(&inv.workflow_vars).unwrap_or_default();
    tokio::fs::write(&vars_file, vars_bytes).await?;

    let compiled_prompt = providers::materialize_cli_assets(
        &isolated_home,
        &inv.skills,
        &inv.rules,
        inv.role.as_ref().map(|r| r.prompt.as_str()),
        &inv.prompt,
    )?;

    let effective_ro = inv.readonly || inv.role.as_ref().is_some_and(|r| r.readonly);
    let in_docker = inv
        .docker_container
        .as_deref()
        .filter(|s| !s.trim().is_empty());

    let (
        runtime_home_str,
        runtime_gate_str,
        runtime_vars_str,
        runtime_route_str,
        workspace_runtime,
        gate_bin,
    ) = if in_docker.is_some() {
        // Docker 模式下 scratch_dir 必须位于挂载的工作区目录内，禁止静默退回宿主机路径导致容器读写失效。
        let rel_scratch = inv
            .scratch_dir
            .strip_prefix(&inv.workspace_dir)
            .map_err(|_| {
                HarnessError::Init(format!(
                    "Docker 沙箱要求 scratch_dir ({}) 位于 workspace_dir ({}) 内部",
                    inv.scratch_dir.display(),
                    inv.workspace_dir.display()
                ))
            })?;
        let base = format!(
            "/workspace/{}",
            rel_scratch.to_string_lossy().replace('\\', "/")
        );
        let clean_base = base.trim_end_matches('/');
        (
            format!("{clean_base}/isolated_home"),
            format!("{clean_base}/gate_result.json"),
            format!("{clean_base}/workflow_vars.json"),
            format!("{clean_base}/route.txt"),
            "/workspace".to_string(),
            std::path::PathBuf::from("flow-gate-mcp"),
        )
    } else {
        (
            isolated_home.to_string_lossy().into_owned(),
            gate_file.to_string_lossy().into_owned(),
            vars_file.to_string_lossy().into_owned(),
            route_file.to_string_lossy().into_owned(),
            inv.workspace_dir.to_string_lossy().into_owned(),
            sandbox::resolve_gate_mcp_bin(),
        )
    };

    let mut mapped_env = inv.env.clone();
    let manager_dec_runtime = mapped_env
        .get("ZHUYE_FLOW_MANAGER_DECISION_FILE")
        .filter(|s| !s.trim().is_empty())
        .map(|raw| {
            if in_docker.is_some() {
                crate::sandbox_agent_exec::map_host_to_container_path(
                    std::path::Path::new(raw),
                    &inv.workspace_dir,
                )
            } else {
                raw.clone()
            }
        });
    if let Some(ref dec_mapped) = manager_dec_runtime {
        mapped_env.insert(
            "ZHUYE_FLOW_MANAGER_DECISION_FILE".to_string(),
            dec_mapped.clone(),
        );
    }

    let invoke_ctx = ProviderInvokeContext {
        host_isolated_home: &isolated_home,
        runtime_isolated_home: &runtime_home_str,
        gate_mcp_bin: &gate_bin,
        gate_file_runtime: &runtime_gate_str,
        vars_file_runtime: &runtime_vars_str,
        manager_decision_file_runtime: manager_dec_runtime.as_deref(),
        mcp_servers: &inv.mcp_servers,
        extra_env: &mapped_env,
        prompt: &compiled_prompt,
        model: inv.model.as_deref(),
        effort: inv.effort.as_deref(),
        resume_session_id: inv.resume_session_id.as_deref(),
        extra_args: &inv.extra_args,
        readonly: effective_ro,
    };
    let prepared = prepare_fn(&invoke_ctx, &workspace_runtime)?;

    // 使用 RAII 守卫管理 Docker 临时 env 文件，任何取消/超时/异常路径均确保自动销毁。
    let mut _docker_env_guard: Option<TempFileGuard> = None;
    let mut cmd = if let Some(cname) = in_docker {
        let xdg_cfg = format!("{runtime_home_str}/.config");
        let xdg_data = format!("{runtime_home_str}/.local/share");
        let tmp_dir = format!("{runtime_home_str}/.tmp");
        let sys_env = [
            ("HOME", runtime_home_str.as_str()),
            ("XDG_CONFIG_HOME", xdg_cfg.as_str()),
            ("XDG_DATA_HOME", xdg_data.as_str()),
            ("TMPDIR", tmp_dir.as_str()),
            ("ZHUYE_FLOW_GATE_FILE", runtime_gate_str.as_str()),
            ("ZHUYE_FLOW_ROUTE_FILE", runtime_route_str.as_str()),
        ];
        let env_path = crate::sandbox_agent_exec::write_docker_env_file(
            &inv.scratch_dir,
            &sys_env,
            &mapped_env,
        )
        .await?;
        let guard = TempFileGuard::new(env_path);
        let mut c = Command::new("docker");
        c.args(["exec", "-i", "-w", "/workspace", "--env-file"])
            .arg(guard.path())
            .arg(cname)
            .arg(bin)
            .args(&prepared.args);
        _docker_env_guard = Some(guard);
        c
    } else {
        let scrubbed_env =
            sandbox::build_scrubbed_env(&isolated_home, &mapped_env, &gate_file, &route_file)?;
        let mut c = Command::new(bin);
        c.args(&prepared.args)
            .current_dir(&inv.workspace_dir)
            .env_clear()
            .envs(&scrubbed_env);
        c
    };
    if prepared.stdin_payload.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let started = std::time::Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| HarnessError::Init(format!("启动外部 CLI `{bin}` 失败: {e}")))?;

    if let (Some(payload), Some(mut stdin_pipe)) = (prepared.stdin_payload, child.stdin.take()) {
        tokio::spawn(async move {
            // 若子进程提前退出关闭 stdin，忽略 BrokenPipe 避免误报噪音
            let _ = stdin_pipe.write_all(payload.as_bytes()).await;
            let _ = stdin_pipe.shutdown().await;
        });
    }

    // 并发流式读取 stderr，保留 exit=0 告警并防止管道阻塞。
    let stderr_tx = inv.event_tx.clone();
    let stderr_run = inv.run_id;
    let stderr_node = inv.node_id.clone();
    let stderr_prov = provider_id.to_string();
    let stderr_task = child.stderr.take().map(|err_pipe| {
        tokio::spawn(async move {
            let mut err_reader = BufReader::new(err_pipe).lines();
            let mut excerpt = String::new();
            while let Ok(Some(line)) = err_reader.next_line().await {
                let (clean, truncated) = flow_domain::truncate_preview_utf8(
                    &line,
                    flow_domain::DEFAULT_COMMAND_PREVIEW_BYTES,
                );
                if excerpt.len() < 4096 {
                    if !excerpt.is_empty() {
                        excerpt.push('\n');
                    }
                    excerpt.push_str(&clean);
                }
                let mut ev = flow_protocol::FlowEvent::new(
                    stderr_run,
                    Some(stderr_node.clone()),
                    flow_protocol::FlowEventCategory::Log,
                    format!("external.{stderr_prov}.stderr"),
                    serde_json::json!({ "line": clean }),
                );
                ev.stream = Some("stderr".to_string());
                ev.truncated = truncated;
                let _ = stderr_tx.send(ev).await;
            }
            excerpt
        })
    });

    let stdout = child.stdout.take().expect("stdout piped");
    let mut reader = BufReader::new(stdout).lines();
    let mut acc = ExternalStreamAccumulator::new(provider_id, parser);

    loop {
        tokio::select! {
            _ = inv.cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(HarnessError::Cancelled);
            }
            line_res = reader.next_line() => {
                match line_res? {
                    Some(line) => {
                        let clean = redact_string(&line);
                        let ev = acc.feed_line(inv.run_id, &inv.node_id, &clean);
                        let _ = inv.event_tx.send(ev).await;
                    }
                    None => break,
                }
            }
        }
    }

    let status = child.wait().await?;
    let stderr_bytes = match stderr_task {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };

    if !status.success() {
        let _ = crate::hook_runner::run_role_hooks(
            &inv,
            "stop",
            &[("ZHUYE_FLOW_STOP_STATUS", "failed")],
        )
        .await;
        return Err(HarnessError::Execution(format!(
            "外部 CLI `{bin}` 非零退出（code={:?}）: {}",
            status.code(),
            stderr_bytes.trim()
        )));
    }

    let parsed = acc.finish();
    if let Ok(raw_gate) = tokio::fs::read_to_string(&gate_file).await
        && let Ok(gate) = serde_json::from_str::<GateResult>(&raw_gate)
    {
        inv.gate_sink.submit(gate).await?;
    } else if let Ok(raw_route) = tokio::fs::read_to_string(&route_file).await {
        let route: Vec<String> = raw_route
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        inv.gate_sink
            .submit(GateResult {
                decision: GateDecision::Pass,
                reason: format!("{display_name} 完成"),
                action_required: None,
                summary: Some(parsed.final_output.clone()),
                jump_to: None,
                findings: vec![],
                route,
                input_schema: vec![],
            })
            .await?;
    }

    let _ = crate::hook_runner::run_role_hooks(
        &inv,
        "stop",
        &[("ZHUYE_FLOW_STOP_STATUS", "succeeded")],
    )
    .await;

    Ok(HarnessOutcome {
        final_output: redact_string(&parsed.final_output),
        usage: parsed.usage,
        stderr_excerpt: if stderr_bytes.is_empty() {
            None
        } else {
            Some(stderr_bytes)
        },
        tool_call_count: parsed.tool_call_count,
        turn_count: parsed.turn_count,
        duration_ms: started.elapsed().as_millis() as u64,
        session_id: parsed.session_id,
        rollout_uri: None,
    })
}
