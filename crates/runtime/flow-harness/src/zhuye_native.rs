#![deny(warnings)]
//! `ZhuYe` 进程内原生嵌入 Harness。
//!
//! 通过只读 `zhuye-agent/` 子模块直接构建 `zhuye::Zhuye` 实例并驱动 `AgentThread`，
//! 注入 `submit_gate_result` 与 `workflow_get_var` 宿主工具，同时按角色规则裁剪可见工具集合，
//! 消费 `zhuye-protocol::EventMsg` 流并精确累计单轮 Token 与成本统计。

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flow_protocol::{AgentRoleSpec, SkillSpec, TokenUsage, from_zhuye_event};
use zhuye::{Submission, Zhuye};
use zhuye_hooks::builtins::PlanModeGate;
use zhuye_protocol::{AbortReason, EventMsg, ReasoningEffortMirror, ThreadId};
use zhuye_sanitize::redact_string;

use crate::zhuye_tools::{SubmitGateResultTool, SubmitManagerDecisionTool, WorkflowGetVarTool};
use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

/// 工作流节点执行期间默认禁用的上游交互/自驱后台插件（保留 `plan-mode` 以支撑只读模式拦截）。
const NON_NODE_DISABLED_PLUGINS: &[&str] = &[
    "goal-mode",
    "goal-queue",
    "workflow-dag",
    "arena",
    "btw",
    "skill-curator",
    "notes-recall",
];

/// 基于 `zhuye` crate 的进程内原生 Harness。
#[derive(Debug, Default)]
pub struct ZhuYeNativeHarness;

impl ZhuYeNativeHarness {
    /// 创建原生 Harness 实例。
    pub fn new() -> Self {
        Self
    }
}

fn compose_system_prompt(inv: &HarnessInvocation) -> String {
    let mut sections = Vec::new();
    if let Some(role) = &inv.role
        && !role.prompt.trim().is_empty()
    {
        sections.push(format!(
            "# 角色设定 ({})\n{}",
            role.name,
            role.prompt.trim()
        ));
    }
    if !inv.rules.is_empty() {
        let mut sorted = inv.rules.clone();
        sorted.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.key.cmp(&b.key)));
        let mut rule_blocks = Vec::with_capacity(sorted.len());
        for rl in &sorted {
            if rl.content.trim().is_empty() {
                rule_blocks.push(format!("- {}: {}", rl.name, rl.description));
            } else {
                rule_blocks.push(format!(
                    "## {} ({})\n{}",
                    rl.name,
                    rl.key,
                    rl.content.trim()
                ));
            }
        }
        sections.push(format!("# 强制工程规范\n{}", rule_blocks.join("\n\n")));
    } else if let Some(role) = &inv.role
        && !role.rules.is_empty()
    {
        sections.push(format!("# 强制规范\n- {}", role.rules.join("\n- ")));
    }
    if inv.readonly {
        sections.push(
            "# 权限限制\n当前节点运行在严格只读模式，严禁修改任何工作区文件或执行写入类操作。"
                .to_string(),
        );
    }
    if sections.is_empty() {
        inv.prompt.clone()
    } else {
        format!("{}\n\n# 节点任务\n{}", sections.join("\n\n"), inv.prompt)
    }
}

async fn materialize_skills(skills: &[SkillSpec], dir: &Path) -> Result<bool, HarnessError> {
    if skills.is_empty() {
        return Ok(false);
    }
    for skill in skills {
        let safe_key: String = skill
            .key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let skill_dir = dir.join(&safe_key);
        tokio::fs::create_dir_all(&skill_dir).await?;
        let md = if skill.content.trim_start().starts_with("---") {
            skill.content.clone()
        } else {
            let desc = if skill.name.trim().is_empty() {
                safe_key.clone()
            } else {
                skill.name.replace('\n', " ").replace('"', "'")
            };
            format!(
                "---\nname: {safe_key}\ndescription: \"{desc}\"\n---\n\n{}\n",
                skill.content
            )
        };
        tokio::fs::write(skill_dir.join("SKILL.md"), md).await?;
        for (rel, body) in &skill.files {
            if let Ok(clean_rel) = flow_domain::validate_workspace_rel_path(rel, false) {
                let target = skill_dir.join(clean_rel);
                if let Some(parent) = target.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(target, body.as_bytes()).await?;
            }
        }
    }
    Ok(true)
}

pub(crate) fn apply_tool_policy(
    agent: &Zhuye,
    role: Option<&AgentRoleSpec>,
    readonly: bool,
) -> Vec<String> {
    let tools = agent.thread().tools();
    let protected: HashSet<&'static str> = [
        "submit_gate_result",
        "workflow_get_var",
        "submit_manager_decision",
        "toolhub_search",
        "request_capability_extension",
    ]
    .into_iter()
    .collect();
    // 只读节点下禁止 Agent 调用 Plan 切换/写入工具，避免自行退出 PlanMode 解除写拦截。
    let readonly_blocked: HashSet<&'static str> = ["EnterPlanMode", "ExitPlanMode", "PlanWrite"]
        .into_iter()
        .collect();
    let allowed: HashSet<&str> = role
        .map(|r| r.allowed_tools.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let denied: HashSet<&str> = role
        .map(|r| r.denied_tools.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let effective_readonly = readonly || role.is_some_and(|r| r.readonly);

    let names = tools.list();
    let mut retained = Vec::new();
    for name in names {
        if protected.contains(name.as_str()) {
            retained.push(name);
            continue;
        }
        let mut remove = denied.contains(name.as_str());
        if !allowed.is_empty() && !allowed.contains(name.as_str()) {
            remove = true;
        }
        if !remove && effective_readonly {
            let is_ro = !readonly_blocked.contains(name.as_str())
                && tools.get(&name).is_some_and(|t| t.is_read_only());
            if !is_ro {
                remove = true;
            }
        }
        if remove {
            tools.unregister(&name);
        } else {
            retained.push(name);
        }
    }
    retained
}

#[async_trait]
impl AgentHarness for ZhuYeNativeHarness {
    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            id: "zhuye".to_string(),
            display_name: "ZhuYe 原生引擎".to_string(),
            in_process: true,
            supports_streaming: true,
            supports_mcp: true,
            supports_hooks: true,
            supports_effort: true,
            supports_resume: true,
            supports_readonly: true,
            supports_tool_policy: true,
            required_env_keys: vec![
                "OPENAI_API_KEY".to_string(),
                "ANTHROPIC_API_KEY".to_string(),
                "GEMINI_API_KEY".to_string(),
                "GOOGLE_API_KEY".to_string(),
                "OLLAMA_HOST".to_string(),
            ],
        }
    }

    async fn health_check(&self) -> Result<(), HarnessError> {
        Ok(())
    }

    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }
        if let Some(cname) = inv
            .docker_container
            .clone()
            .filter(|s| !s.trim().is_empty())
        {
            return crate::sandbox_agent_exec::execute_native_in_docker(inv, &cname).await;
        }
        execute_local_native(inv).await
    }
}

/// 在当前进程内直接运行 `ZhuYe` 原生 Agent（亦供容器内 `flow-sandbox-exec agent` 复用）。
pub async fn execute_local_native(inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
    let started = std::time::Instant::now();
    // 执行角色级 session_start 生命周期钩子
    crate::hook_runner::run_role_hooks(&inv, "session_start", &[]).await?;

    let raw_model = inv
        .model
        .clone()
        .or_else(|| inv.role.as_ref().and_then(|r| r.default_model.clone()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "default")
        .or_else(|| {
            inv.env
                .get("ZHUYE_FLOW_DEFAULT_MODEL")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s != "default")
        })
        .or_else(|| std::env::var("ZHUYE_MODEL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "mock".to_string());
    let model = crate::native_endpoints::normalize_native_model_spec(&raw_model, &inv.env);

    let rollout_dir = inv.scratch_dir.join("rollout");
    let traces_dir = inv.scratch_dir.join("traces");
    let skills_dir = inv.scratch_dir.join("skills");
    let has_skills = materialize_skills(&inv.skills, &skills_dir).await?;
    let effective_readonly = inv.readonly || inv.role.as_ref().is_some_and(|r| r.readonly);
    let prompt = compose_system_prompt(&inv);

    // 在 ZhuyeBuilder::build() 前构建模型注册表，避免仅凭 Vault 注入 API Key 时报 NoProvider。
    let registry = crate::native_endpoints::build_native_registry(&model, &inv.env)?;

    let disabled_plugins: Vec<String> = NON_NODE_DISABLED_PLUGINS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let mut builder = Zhuye::builder(model.clone())
        .workspace(&inv.workspace_dir)
        .approvals(false)
        .plan_mode(effective_readonly)
        .with_disabled_plugins(disabled_plugins)
        .with_model_registry(registry)
        .cancel_token(inv.cancel.clone())
        .with_rollout_dir(&rollout_dir)
        .with_traces_dir(traces_dir);
    if has_skills {
        builder = builder.with_skills_dir(&skills_dir);
    }
    if let Some(raw_sid) = inv
        .resume_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Ok(uuid) = uuid::Uuid::parse_str(raw_sid)
    {
        builder = builder.resume(ThreadId(uuid));
    }
    let agent = builder
        .build()
        .map_err(|e| HarnessError::Init(e.to_string()))?;

    // 将节点级推理强度（low/medium/high/xhigh/max/ultra）透传至原生 AgentConfig。
    if let Some(raw_effort) = inv
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match raw_effort.parse::<ReasoningEffortMirror>() {
            Ok(effort) => agent.thread().config().set_effort(effort),
            Err(err) => {
                tracing::warn!(effort = %raw_effort, error = %err, "忽略非法推理强度 effort 参数");
            }
        }
    }

    let tools_reg = agent.thread().tools();
    tools_reg.register_with_source(
        zhuye_tools::ToolSource::Runtime,
        Arc::new(SubmitGateResultTool::new(inv.gate_sink.clone())),
    );
    tools_reg.register_with_source(
        zhuye_tools::ToolSource::Runtime,
        Arc::new(WorkflowGetVarTool::new(inv.workflow_vars.clone())),
    );
    if let Some(dec_path) = inv
        .env
        .get("ZHUYE_FLOW_MANAGER_DECISION_FILE")
        .filter(|s| !s.trim().is_empty())
    {
        tools_reg.register_with_source(
            zhuye_tools::ToolSource::Runtime,
            Arc::new(SubmitManagerDecisionTool::new(std::path::PathBuf::from(
                dec_path,
            ))),
        );
    }
    if !inv.mcp_servers.is_empty() {
        for tool in crate::mcp_bridge::build_tools_for_servers(&inv.mcp_servers, &inv.env).await {
            tools_reg.register_with_source(zhuye_tools::ToolSource::Runtime, tool);
        }
    }
    crate::zhuye_toolhub_tools::register_toolhub_tools_for_native(&inv, &tools_reg);

    let retained_tools = apply_tool_policy(&agent, inv.role.as_ref(), effective_readonly);
    if effective_readonly {
        // 先卸载 plan-mode 插件挂载的默认 PlanModeGate，再替换为包含工作流宿主工具的白名单实例，
        // 避免默认白名单误拦 submit_gate_result / workflow_get_var / submit_manager_decision。
        agent.thread().hook_engine().unregister("plan_mode_gate");
        agent
            .thread()
            .register_hook(PlanModeGate::with_allowlist(retained_tools));
    }

    let mut stream = agent
        .submit_with_session(Submission::user_input(prompt))
        .await;
    let mut final_output = String::new();
    let mut streamed_buffer = String::new();
    let mut per_call_usage = TokenUsage::default();
    let mut turn_total_usage = TokenUsage::default();
    let mut tool_call_count = 0u64;
    let mut turn_count = 0u64;
    let mut session_tid: Option<ThreadId> = agent.thread().config().session_id;
    let mut abort_err: Option<HarnessError> = None;

    loop {
        let ev = tokio::select! {
            _ = inv.cancel.cancelled() => {
                abort_err = Some(HarnessError::Cancelled);
                break;
            }
            maybe_ev = stream.next() => match maybe_ev {
                Some(ev) => ev,
                None => break,
            },
        };
        match &ev.msg {
            EventMsg::SessionConfigured(sc) => {
                session_tid = Some(sc.session_id);
            }
            EventMsg::AgentMessage(msg) => final_output = msg.text.clone(),
            EventMsg::AgentMessageDelta(delta) => streamed_buffer.push_str(&delta.delta),
            EventMsg::AgentMessageReset(_) => streamed_buffer.clear(),
            EventMsg::ToolCallBegin(_) => tool_call_count += 1,
            EventMsg::TurnStarted(_) => turn_count += 1,
            EventMsg::TokenCount(tc) => {
                let delta = TokenUsage {
                    input_tokens: u64::from(tc.input_tokens),
                    output_tokens: u64::from(tc.output_tokens),
                    cache_read_tokens: u64::from(tc.cached_tokens),
                    cache_write_tokens: u64::from(tc.cache_write_tokens),
                    reasoning_tokens: 0,
                    cost_usd: tc.cost_usd.unwrap_or(0.0),
                    provider: tc.provider.clone().unwrap_or_default(),
                    model: tc.model.clone().unwrap_or_default(),
                };
                if tc.turn_total {
                    turn_total_usage.add_assign(&delta);
                } else {
                    per_call_usage.add_assign(&delta);
                }
            }
            EventMsg::TurnAborted(ab) => {
                let _ = inv
                    .event_tx
                    .send(from_zhuye_event(inv.run_id, &inv.node_id, &ev))
                    .await;
                abort_err = Some(match &ab.reason {
                    AbortReason::UserInterrupt | AbortReason::Shutdown => HarnessError::Cancelled,
                    AbortReason::Error { code, message } => {
                        HarnessError::Execution(format!("Turn 中止 [{code}]: {message}"))
                    }
                });
                break;
            }
            EventMsg::Error(err) => {
                let _ = inv
                    .event_tx
                    .send(from_zhuye_event(inv.run_id, &inv.node_id, &ev))
                    .await;
                abort_err = Some(HarnessError::Execution(err.message.clone()));
                break;
            }
            _ => {}
        }
        let _ = inv
            .event_tx
            .send(from_zhuye_event(inv.run_id, &inv.node_id, &ev))
            .await;
    }

    // 显式关闭 AgentThread，确保后台任务/子代理收尾且 JSONL rollout 刷盘完毕。
    let _ = agent
        .thread()
        .shutdown_and_wait(Duration::from_secs(5))
        .await;

    if let Some(err) = abort_err {
        let _ = crate::hook_runner::run_role_hooks(
            &inv,
            "stop",
            &[("ZHUYE_FLOW_STOP_STATUS", "failed")],
        )
        .await;
        return Err(err);
    }

    let _ = crate::hook_runner::run_role_hooks(
        &inv,
        "stop",
        &[("ZHUYE_FLOW_STOP_STATUS", "succeeded")],
    )
    .await;

    if final_output.is_empty() {
        final_output = streamed_buffer;
    }
    let per_sum = per_call_usage.input_tokens
        + per_call_usage.output_tokens
        + per_call_usage.cache_read_tokens
        + per_call_usage.cache_write_tokens;
    let turn_sum = turn_total_usage.input_tokens
        + turn_total_usage.output_tokens
        + turn_total_usage.cache_read_tokens
        + turn_total_usage.cache_write_tokens;
    let (mut usage, fallback) = if per_sum >= turn_sum && per_sum > 0 {
        (per_call_usage, turn_total_usage)
    } else {
        (turn_total_usage, per_call_usage)
    };
    if usage.cost_usd == 0.0 && fallback.cost_usd > 0.0 {
        usage.cost_usd = fallback.cost_usd;
    }
    if usage.provider.is_empty() && !fallback.provider.is_empty() {
        usage.provider = fallback.provider;
    }
    if usage.model.is_empty() && !fallback.model.is_empty() {
        usage.model = fallback.model;
    }

    let rollout_uri = session_tid
        .and_then(|sid| {
            zhuye::find_file_by_session_id(&rollout_dir, &sid)
                .ok()
                .flatten()
        })
        .map(|p| p.to_string_lossy().into_owned());

    Ok(HarnessOutcome {
        final_output: redact_string(&final_output),
        usage,
        stderr_excerpt: None,
        tool_call_count,
        turn_count,
        duration_ms: started.elapsed().as_millis() as u64,
        session_id: session_tid.map(|id| id.to_string()),
        rollout_uri,
    })
}

#[cfg(test)]
#[path = "zhuye_native_tests.rs"]
mod tests;
