#![deny(warnings)]
//! 基于上游 `zhuye_discussion` 的多子代理评议与主代理定论适配器。
//!
//! - 在线模式：构建 `Zhuye` 并提取 `subagent_factory()`，通过 `wire_participant_tools`
//!   绑定独立通信工具与 `AgentSection`（`model` / `max_turns` / `allowed_skills`），
//!   运行 `DiscussionOrchestrator` 并将 `EventMsg::Collab*` 转为 `FlowEvent`，
//!   再由 Lead 会话汇总为结构化 [`CouncilVerdict`]。
//! - 离线 `mock` 模式：不依赖外部 LLM，通过同一 `DiscussionOrchestrator` + `MessageBus`
//!   状态机产生确定性讨论记录与 [`CouncilVerdict`]（支持 `[[mock:verdict=...]]` 指令）。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use flow_protocol::{
    CouncilDecisionKind, CouncilVerdict, DiscussionLeadSpec, DiscussionModeSpec,
    DiscussionParticipantSpec, FlowEvent, FlowEventCategory, TokenUsage, ToolHubCatalogEntry,
    ToolRuntimeKind, from_zhuye_event,
};
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zhuye::{Submission, Zhuye};
use zhuye_discussion::{
    AgentId, AgentSection, DiscussionConfig, DiscussionId, DiscussionMessage, DiscussionMode,
    DiscussionOrchestrator, DiscussionResult, DiscussionToolSet, MessageBus, MessageId,
    MessageKind, build_context, prompt_for_closure, wire_participant_tools,
};
use zhuye_protocol::EventMsg;

use crate::HarnessError;
use crate::native_endpoints::build_native_registry;
pub use crate::zhuye_discussion_tool::ConveneToolCouncilTool;

/// 多子代理评议输入请求。
#[derive(Debug, Clone)]
pub struct DiscussionRunRequest {
    pub run_id: Uuid,
    pub node_id: String,
    pub topic: String,
    pub mode: DiscussionModeSpec,
    pub max_rounds: u32,
    pub consensus_window: u32,
    pub judge: bool,
    pub participants: Vec<DiscussionParticipantSpec>,
    pub lead: Option<DiscussionLeadSpec>,
    pub workspace_dir: PathBuf,
    pub scratch_dir: PathBuf,
    pub toolhub_catalog: Vec<ToolHubCatalogEntry>,
    pub env: BTreeMap<String, String>,
    pub model_hint: Option<String>,
    pub event_tx: mpsc::Sender<FlowEvent>,
    pub cancel: CancellationToken,
}

/// 多子代理评议执行结果。
#[derive(Debug, Clone)]
pub struct DiscussionRunOutcome {
    pub verdict: CouncilVerdict,
    pub transcript: String,
    pub usage: TokenUsage,
}

fn sanitize_role(raw: &str, idx: usize) -> String {
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '_' || c == '-');
    if trimmed.is_empty() {
        format!("panelist_{}", idx + 1)
    } else {
        trimmed.to_string()
    }
}

fn parse_mock_directive(topic: &str, key: &str) -> Option<String> {
    let marker = format!("[[mock:{key}=");
    let start = topic.find(&marker)? + marker.len();
    let end = topic[start..].find("]]")?;
    Some(topic[start..start + end].trim().to_string())
}

fn extract_verdict_from_text(
    text: &str,
    default_tool_key: Option<String>,
) -> Option<CouncilVerdict> {
    let trimmed = text.trim();
    let candidate = if let Some(s) = trimmed.find('{')
        && let Some(e) = trimmed.rfind('}')
        && e >= s
    {
        &trimmed[s..=e]
    } else {
        trimmed
    };
    let mut v: CouncilVerdict = serde_json::from_str(candidate).ok()?;
    if v.recommended_tool_key.is_none() {
        v.recommended_tool_key = default_tool_key;
    }
    Some(v)
}

fn is_mock_mode(model: &str, env: &BTreeMap<String, String>) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m == "mock"
        || m.starts_with("mock:")
        || env
            .get("ZHUYE_MODEL")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("mock"))
}

fn resolve_default_participants(req: &DiscussionRunRequest) -> Vec<DiscussionParticipantSpec> {
    if !req.participants.is_empty() {
        return req.participants.clone();
    }
    vec![
        DiscussionParticipantSpec {
            role: "tool_architect".to_string(),
            system_prompt: Some(
                "你从复用性与工程边界角度评估是否确需沉淀项目专属工具，优先检索 ToolHub 既有能力，避免过度设计。".to_string(),
            ),
            ..Default::default()
        },
        DiscussionParticipantSpec {
            role: "tool_security".to_string(),
            system_prompt: Some(
                "你从最小权限、网络隔离、密钥安全与回归成本角度审查风险，识别一次性伪需求或高风险操作。".to_string(),
            ),
            ..Default::default()
        },
    ]
}

fn synthesize_offline_verdict(
    req: &DiscussionRunRequest,
    rounds_completed: u32,
    consensus_reached: bool,
) -> CouncilVerdict {
    let forced_action =
        parse_mock_directive(&req.topic, "verdict").and_then(|s| CouncilDecisionKind::parse(&s));
    let forced_key = parse_mock_directive(&req.topic, "tool_key");
    let matched_existing = req.toolhub_catalog.iter().find(|entry| {
        let low_topic = req.topic.to_ascii_lowercase();
        low_topic.contains(&entry.key.to_ascii_lowercase())
    });
    let decision = forced_action.unwrap_or_else(|| {
        let low = req.topic.to_ascii_lowercase();
        if low.contains("iterate") || low.contains("迭代") || low.contains("回归") {
            CouncilDecisionKind::Iterate
        } else if matched_existing.is_some() && !low.contains("new tool") && !low.contains("新建")
        {
            CouncilDecisionKind::ReuseExisting
        } else {
            CouncilDecisionKind::Build
        }
    });
    let recommended_tool_key = forced_key.or_else(|| matched_existing.map(|e| e.key.clone()));
    let recommended_runtime = parse_mock_directive(&req.topic, "runtime")
        .and_then(|s| ToolRuntimeKind::parse(&s))
        .or(Some(ToolRuntimeKind::Script));
    CouncilVerdict {
        decision,
        recommended_tool_key,
        target_version: matched_existing.map(|e| e.version.clone()),
        recommended_runtime,
        security_risk: Some("low".to_string()),
        summary: format!("多子代理评议完成，裁决为 `{}`", decision.as_str()),
        dissenting_points: vec![],
        rationale: "基于离线评议状态机与 ToolHub 目录匹配结果生成确定性结论。".to_string(),
        rounds_completed,
        consensus_reached,
    }
}

fn discussion_result_meta(res: &DiscussionResult) -> (u32, bool) {
    match res {
        DiscussionResult::Consensus { final_round, .. } => (final_round + 1, true),
        DiscussionResult::NoConsensus {
            rounds_completed, ..
        } => (*rounds_completed, false),
        DiscussionResult::Finished { final_round, .. } => (final_round + 1, true),
    }
}

fn make_event_sink(
    run_id: Uuid,
    node_id: String,
    event_tx: mpsc::Sender<FlowEvent>,
) -> Arc<dyn Fn(EventMsg) + Send + Sync> {
    Arc::new(move |msg: EventMsg| {
        let wrapped = zhuye_protocol::Event {
            id: String::new(),
            seq: 0,
            msg,
        };
        let ev = from_zhuye_event(run_id, &node_id, &wrapped);
        let _ = event_tx.try_send(ev);
    })
}

/// 运行多子代理讨论并由主代理综合定论。
pub async fn run_discussion_with_lead(
    req: DiscussionRunRequest,
) -> Result<DiscussionRunOutcome, HarnessError> {
    tokio::fs::create_dir_all(&req.scratch_dir)
        .await
        .map_err(|e| HarnessError::Init(format!("创建讨论临时目录失败: {e}")))?;
    let participants_spec = resolve_default_participants(&req);
    let participants: Vec<AgentId> = participants_spec
        .iter()
        .enumerate()
        .map(|(i, p)| AgentId(sanitize_role(&p.role, i)))
        .collect();
    let mode = match req.mode {
        DiscussionModeSpec::Concurrent => DiscussionMode::Concurrent,
        DiscussionModeSpec::Sequential => DiscussionMode::Sequential,
    };
    let disc_id = DiscussionId::new();
    let bus = MessageBus::new(disc_id, participants.clone(), 64);
    let round_counter = Arc::new(AtomicU32::new(0));
    let model = req
        .model_hint
        .clone()
        .or_else(|| req.env.get("ZHUYE_MODEL").cloned())
        .or_else(|| req.env.get("ZHUYE_FLOW_DEFAULT_MODEL").cloned())
        .unwrap_or_else(|| "mock".to_string());

    let config = DiscussionConfig {
        mode,
        participants: participants.clone(),
        topic: req.topic.clone(),
        consensus_window: req.consensus_window,
        max_rounds: req.max_rounds.max(1),
        mailbox_capacity: 64,
        judge: req.judge,
    };
    let sink = make_event_sink(req.run_id, req.node_id.clone(), req.event_tx.clone());

    if is_mock_mode(&model, &req.env) {
        let orch = DiscussionOrchestrator::with_event_sink(
            config,
            bus.clone(),
            None,
            req.cancel.child_token(),
            None,
            round_counter,
            Some(sink),
        )
        .map_err(|e| HarnessError::Execution(e.to_string()))?;
        let bus_for_closure = bus.clone();
        let topic_copy = req.topic.clone();
        let disc_res = orch
            .run(
                move |agent, round, _history| {
                    let b = bus_for_closure.clone();
                    let t = topic_copy.clone();
                    async move {
                        let msg = DiscussionMessage {
                            id: MessageId(0),
                            discussion_id: disc_id,
                            from: agent.clone(),
                            kind: if round >= 1 {
                                MessageKind::Consensus
                            } else {
                                MessageKind::Utterance
                            },
                            content: format!(
                                "[{agent} 第 {} 轮] 针对议题 `{}` 完成复用性、边界与安全性评估。",
                                round + 1,
                                t.chars().take(80).collect::<String>()
                            ),
                            recipients: vec![],
                            round,
                            token_usage: BTreeMap::new(),
                        };
                        let _ = b.route(msg).await;
                        Ok(())
                    }
                },
                |_| {},
            )
            .await
            .map_err(|e| HarnessError::Execution(e.to_string()))?;
        let (rounds_completed, consensus_reached) = discussion_result_meta(&disc_res);
        let verdict = synthesize_offline_verdict(&req, rounds_completed, consensus_reached);
        return Ok(DiscussionRunOutcome {
            verdict,
            transcript: bus.format_transcript(),
            usage: TokenUsage {
                input_tokens: participants.len() as u64,
                output_tokens: participants.len() as u64,
                provider: "zhuye".to_string(),
                model: "mock".to_string(),
                ..Default::default()
            },
        });
    }

    let registry = build_native_registry(&model, &req.env)?;
    let resolved_model = model.clone();
    let rollout_dir = req.scratch_dir.join("rollout");
    let traces_dir = req.scratch_dir.join("traces");
    let session_cancel = req.cancel.child_token();
    let agent = Zhuye::builder(resolved_model.clone())
        .workspace(&req.workspace_dir)
        .approvals(false)
        .plan_mode(true)
        .with_model_registry(registry)
        .with_isolated_skills(true)
        .with_isolated_mcp(true)
        .cancel_token(session_cancel.clone())
        .with_rollout_dir(&rollout_dir)
        .with_traces_dir(&traces_dir)
        .build_async()
        .await
        .map_err(|e| HarnessError::Init(format!("初始化讨论宿主失败: {e}")))?;

    let factory = agent
        .subagent_factory()
        .ok_or_else(|| HarnessError::Init("上游 Zhuye 未启用 SubAgentFactory".to_string()))?;
    let finished_flag = Arc::new(Mutex::new(false));
    let mut toolset_usage: HashMap<AgentId, Arc<Mutex<Option<zhuye_protocol::TokenUsage>>>> =
        HashMap::new();
    let mut participant_sets = Vec::with_capacity(participants.len());
    let mut sections = Vec::with_capacity(participants.len());
    for (p_id, spec) in participants.iter().zip(participants_spec.iter()) {
        let usage_slot = Arc::new(Mutex::new(None));
        let toolset = DiscussionToolSet::with_usage(
            p_id.clone(),
            bus.clone(),
            finished_flag.clone(),
            round_counter.clone(),
            usage_slot.clone(),
        );
        toolset_usage.insert(p_id.clone(), usage_slot);
        participant_sets.push((p_id.clone(), toolset));
        sections.push(AgentSection {
            role: p_id.0.clone(),
            system_prompt: spec.system_prompt.clone().unwrap_or_else(|| {
                format!("你是多代理评议成员 {}，请基于事实发言并推动共识。", p_id.0)
            }),
            allowed_tools: spec.allowed_tools.clone(),
            model: spec.model.clone(),
            max_turns: spec.max_turns,
            allowed_skills: spec.allowed_skills.clone(),
        });
    }
    let base_tools_arc = agent.thread().tools();
    let _union = wire_participant_tools(&factory, Some(base_tools_arc.as_ref()), &participant_sets);
    let llm_ctx = build_context(
        factory.clone(),
        req.topic.clone(),
        &participants,
        &sections,
        toolset_usage,
    )
    .map_err(|e| HarnessError::Init(format!("装配讨论上下文失败: {e}")))?;
    let orch = DiscussionOrchestrator::with_event_sink(
        config,
        bus.clone(),
        Some(factory),
        session_cancel.clone(),
        None,
        round_counter,
        Some(sink),
    )
    .map_err(|e| HarnessError::Execution(e.to_string()))?;

    let disc_res = orch
        .run(prompt_for_closure(llm_ctx, bus.clone()), |_| {})
        .await
        .map_err(|e| HarnessError::Execution(format!("讨论编排执行失败: {e}")))?;
    let transcript = bus.format_transcript();
    let (rounds_completed, consensus_reached) = discussion_result_meta(&disc_res);

    let lead_prompt = format!(
        "{}\n\n# 议题\n{}\n\n# 讨论纪要\n{}\n\n请只输出一个符合 CouncilVerdict 结构的 JSON 对象（字段：decision[build|iterate|reuse_existing|reject], recommended_tool_key, target_version, recommended_runtime, security_risk, summary, dissenting_points, rationale）。",
        req.lead
            .as_ref()
            .and_then(|l| l.system_prompt.as_deref())
            .unwrap_or("你是主代理（Lead），请综合各方意见给出唯一明确结论。"),
        req.topic,
        transcript
    );
    let mut stream = agent
        .submit_with_session(Submission::user_input(lead_prompt))
        .await;
    let mut lead_text = String::new();
    let mut total_usage = TokenUsage {
        provider: "zhuye".to_string(),
        model: resolved_model,
        ..Default::default()
    };
    while let Some(ev) = stream.next().await {
        match ev.msg {
            EventMsg::AgentMessage(m) => lead_text = m.text,
            EventMsg::AgentMessageDelta(d) => lead_text.push_str(&d.delta),
            EventMsg::TokenCount(tc) => {
                total_usage.input_tokens += u64::from(tc.input_tokens);
                total_usage.output_tokens += u64::from(tc.output_tokens);
            }
            EventMsg::TurnComplete(_) => break,
            _ => {}
        }
    }
    session_cancel.cancel();

    let mut verdict = extract_verdict_from_text(&lead_text, None)
        .unwrap_or_else(|| synthesize_offline_verdict(&req, rounds_completed, consensus_reached));
    verdict.rounds_completed = rounds_completed;
    verdict.consensus_reached = consensus_reached;
    let _ = req.event_tx.try_send(FlowEvent::new(
        req.run_id,
        Some(req.node_id),
        FlowEventCategory::Control,
        "discussion.verdict",
        json!(verdict),
    ));
    Ok(DiscussionRunOutcome {
        verdict,
        transcript,
        usage: total_usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offline_discussion_emits_verdict_and_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel(32);
        let outcome = run_discussion_with_lead(DiscussionRunRequest {
            run_id: Uuid::new_v4(),
            node_id: "council".to_string(),
            topic: "评估新工具 [[mock:verdict=iterate]] [[mock:tool_key=json-helper]]".to_string(),
            mode: DiscussionModeSpec::Concurrent,
            max_rounds: 3,
            consensus_window: 1,
            judge: false,
            participants: vec![],
            lead: None,
            workspace_dir: dir.path().to_path_buf(),
            scratch_dir: dir.path().join("scratch"),
            toolhub_catalog: vec![],
            env: BTreeMap::new(),
            model_hint: Some("mock".to_string()),
            event_tx: tx,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
        assert_eq!(outcome.verdict.decision, CouncilDecisionKind::Iterate);
        assert_eq!(
            outcome.verdict.recommended_tool_key.as_deref(),
            Some("json-helper")
        );
        assert!(outcome.verdict.consensus_reached);
        assert!(outcome.transcript.contains("tool_architect"));
    }
}
