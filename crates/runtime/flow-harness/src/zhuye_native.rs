#![deny(warnings)]
//! `ZhuYe` 进程内原生嵌入 Harness。
//!
//! 通过只读 `zhuye-agent/` 子模块直接构建 `zhuye::Zhuye` 实例并驱动 `AgentThread`，
//! 注入 `submit_gate_result` 与 `workflow_get_var` 宿主工具，同时按角色规则裁剪可见工具集合，
//! 消费 `zhuye-protocol::EventMsg` 流并精确累计单轮 Token 与成本统计。

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use flow_protocol::{AgentRoleSpec, SkillSpec, TokenUsage, from_zhuye_event};
use zhuye::{Submission, Zhuye};
use zhuye_hooks::builtins::PlanModeGate;
use zhuye_protocol::EventMsg;
use zhuye_sanitize::redact_string;

use crate::zhuye_tools::{SubmitGateResultTool, SubmitManagerDecisionTool, WorkflowGetVarTool};
use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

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

fn apply_tool_policy(agent: &Zhuye, role: Option<&AgentRoleSpec>, readonly: bool) -> Vec<String> {
    let tools = agent.thread().tools();
    let protected: HashSet<&'static str> = [
        "submit_gate_result",
        "workflow_get_var",
        "submit_manager_decision",
    ]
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
            let is_ro = tools.get(&name).is_some_and(|t| t.is_read_only());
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
    let model = inv
        .model
        .clone()
        .or_else(|| inv.role.as_ref().and_then(|r| r.default_model.clone()))
        .or_else(|| std::env::var("ZHUYE_MODEL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "mock".to_string());

    let rollout_dir = inv.scratch_dir.join("rollout");
    let traces_dir = inv.scratch_dir.join("traces");
    let skills_dir = inv.scratch_dir.join("skills");
    let has_skills = materialize_skills(&inv.skills, &skills_dir).await?;
    let effective_readonly = inv.readonly || inv.role.as_ref().is_some_and(|r| r.readonly);
    let prompt = compose_system_prompt(&inv);

    let mut builder = Zhuye::builder(model.clone())
        .workspace(&inv.workspace_dir)
        .approvals(false)
        .cancel_token(inv.cancel.clone())
        .with_rollout_dir(rollout_dir)
        .with_traces_dir(traces_dir);
    if has_skills {
        builder = builder.with_skills_dir(&skills_dir);
    }
    let agent = builder
        .build()
        .map_err(|e| HarnessError::Init(e.to_string()))?;

    crate::native_endpoints::apply_custom_endpoints(agent.thread().registry(), &model, &inv.env)?;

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
            Arc::new(SubmitManagerDecisionTool::new(std::path::PathBuf::from(dec_path))),
        );
    }
    if !inv.mcp_servers.is_empty() {
        for tool in crate::mcp_bridge::build_tools_for_servers(&inv.mcp_servers, &inv.env).await {
            tools_reg.register_with_source(zhuye_tools::ToolSource::Runtime, tool);
        }
    }

    let retained_tools = apply_tool_policy(&agent, inv.role.as_ref(), effective_readonly);
    if effective_readonly {
        agent
            .thread()
            .register_hook(PlanModeGate::with_allowlist(retained_tools));
    }

    let mut stream = agent.submit(Submission::user_input(prompt)).await;
    let mut final_output = String::new();
    let mut streamed_buffer = String::new();
    let mut per_call_usage = TokenUsage::default();
    let mut turn_total_usage = TokenUsage::default();
    let mut tool_call_count = 0u64;
    let mut turn_count = 0u64;

    while let Some(ev) = stream.next().await {
        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }
        match &ev.msg {
            EventMsg::AgentMessage(msg) => final_output = msg.text.clone(),
            EventMsg::AgentMessageDelta(delta) => streamed_buffer.push_str(&delta.delta),
            EventMsg::AgentMessageReset(_) => streamed_buffer.clear(),
            EventMsg::ToolCallBegin(_) => tool_call_count += 1,
            EventMsg::TurnStarted(_) => turn_count += 1,
            EventMsg::TokenCount(tc) => {
                // 注：上游 zhuye-protocol::TokenCountEvent 暂未暴露 reasoning_tokens 字段。
                let delta = TokenUsage {
                    input_tokens: u64::from(tc.input_tokens),
                    output_tokens: u64::from(tc.output_tokens),
                    cache_read_tokens: u64::from(tc.cached_tokens),
                    cache_write_tokens: u64::from(tc.cache_write_tokens),
                    reasoning_tokens: 0,
                    cost_usd: tc.cost_usd.unwrap_or(0.0),
                    provider: String::new(),
                    model: String::new(),
                };
                if tc.turn_total {
                    turn_total_usage.add_assign(&delta);
                } else {
                    per_call_usage.add_assign(&delta);
                }
            }
            EventMsg::Error(err) => {
                let _ = inv.event_tx.send(from_zhuye_event(inv.run_id, &inv.node_id, &ev)).await;
                return Err(HarnessError::Execution(err.message.clone()));
            }
            _ => {}
        }
        let _ = inv.event_tx.send(from_zhuye_event(inv.run_id, &inv.node_id, &ev)).await;
    }

    if final_output.is_empty() {
        final_output = streamed_buffer;
    }
    let usage = if per_call_usage.input_tokens + per_call_usage.output_tokens > 0 {
        per_call_usage
    } else {
        turn_total_usage
    };
    Ok(HarnessOutcome {
        final_output: redact_string(&final_output),
        usage,
        stderr_excerpt: None,
        tool_call_count,
        turn_count,
        duration_ms: started.elapsed().as_millis() as u64,
        session_id: None,
        rollout_uri: None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use flow_protocol::GateDecision;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    use super::*;
    use crate::MemoryGateSink;

    #[tokio::test]
    async fn readonly_role_prunes_write_tools_and_keeps_workflow_tools() {
        let dir = tempfile::tempdir().unwrap();
        let agent = Zhuye::builder("mock")
            .workspace(dir.path())
            .approvals(false)
            .build()
            .unwrap();
        let sink = Arc::new(MemoryGateSink::new());
        agent
            .thread()
            .tools()
            .register(Arc::new(SubmitGateResultTool::new(sink)));
        agent
            .thread()
            .tools()
            .register(Arc::new(WorkflowGetVarTool::new(BTreeMap::new())));
        agent
            .thread()
            .tools()
            .register(Arc::new(SubmitManagerDecisionTool::new(
                dir.path().join("manager_decision.json"),
            )));

        let retained = apply_tool_policy(&agent, None, true);
        assert!(retained.contains(&"submit_gate_result".to_string()));
        assert!(retained.contains(&"workflow_get_var".to_string()));
        assert!(retained.contains(&"submit_manager_decision".to_string()));
        assert!(!retained.contains(&"write".to_string()));
        assert!(!retained.contains(&"edit".to_string()));
        assert!(agent.thread().tools().get("write").is_none());
    }

    #[tokio::test]
    async fn zhuye_native_executes_offline_with_mock_model() {
        let dir = tempfile::tempdir().unwrap();
        let sink = Arc::new(MemoryGateSink::new());
        let (tx, mut rx) = mpsc::channel(64);

        let inv = HarnessInvocation {
            run_id: Uuid::new_v4(),
            node_id: "n_zhuye".to_string(),
            prompt: "请分析当前目录结构".to_string(),
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join(".scratch"),
            model: Some("mock".to_string()),
            effort: None,
            role: Some(AgentRoleSpec {
                key: "reviewer".to_string(),
                name: "只读审校员".to_string(),
                readonly: true,
                prompt: "仅负责审校，禁止修改文件。".to_string(),
                ..AgentRoleSpec::default()
            }),
            readonly: true,
            skills: vec![SkillSpec {
                key: "audit-skill".to_string(),
                name: "Audit Skill".to_string(),
                content: "Always report evidence.".to_string(),
                files: Default::default(),
            }],
            mcp_servers: vec![],
            rules: vec![],
            docker_container: None,
            workflow_vars: BTreeMap::from([("branch".to_string(), serde_json::json!("develop"))]),
            env: BTreeMap::new(),
            gate_sink: sink.clone(),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };

        let out = ZhuYeNativeHarness::new().execute(inv).await.unwrap();
        assert!(!out.final_output.is_empty());

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(!events.is_empty());

        // 直接验证 SubmitGateResultTool 本身结构化上报链路
        let ctx_agent = Zhuye::builder("mock")
            .workspace(dir.path())
            .build()
            .unwrap();
        let submit_tool = ctx_agent.thread().tools();
        submit_tool.register(Arc::new(SubmitGateResultTool::new(sink.clone())));
        let t = submit_tool.get("submit_gate_result").unwrap();
        let mut tctx = ctx_agent.thread().config().shared_tool_context();
        tctx.timeout = std::time::Duration::from_secs(5);
        tctx.call_id = "c1".to_string();
        t.execute(
            tctx,
            serde_json::json!({
                "decision": "rework",
                "reason": "发现缺少单测",
                "route": ["fix"]
            }),
        )
        .await
        .unwrap();
        let gate = sink.take().unwrap();
        assert_eq!(gate.decision, GateDecision::Rework);
        assert_eq!(gate.route, vec!["fix"]);
    }
}
