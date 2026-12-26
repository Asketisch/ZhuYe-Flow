#![deny(warnings)]
//! 全离线确定性 `MockHarness`，用于零真实 LLM 费用的自动化测试门禁。
//!
//! 支持提示词内嵌指令：
//! - `[[mock:fail]]` / `[[mock:rework]]` / `[[mock:rework:原因]]` / `[[mock:rework:target:原因]]`
//! - `[[mock:human]]` / `[[mock:human:操作]]` / `[[mock:input:field1,field2:提示]]`
//! - `[[mock:route=a,b]]`：上报分支路由标签
//! - `[[mock:output=自定义输出]]`：指定返回输出文本
//! - `[[mock:write:rel_path:content]]`：向工作区安全写入文件（拦截路径穿越）
//! - `[[mock:delay_ms=N]]`：模拟耗时（支持协作取消中断）
//! - `[[mock:usage=in,out]]`：上报指定 Token 用量

use std::path::Component;
use std::time::Duration;

use async_trait::async_trait;
use flow_protocol::{
    FlowEvent, FlowEventCategory, GateDecision, GateFinding, GateResult, InputFieldSpec,
    InputFieldType, TokenUsage,
};

use crate::{AgentHarness, HarnessCapabilities, HarnessError, HarnessInvocation, HarnessOutcome};

/// 离线模拟 Agent Harness。
#[derive(Debug, Default)]
pub struct MockHarness;

impl MockHarness {
    /// 创建离线模拟 Harness。
    pub fn new() -> Self {
        Self
    }
}

fn extract_tag_value<'a>(prompt: &'a str, prefix: &str) -> Option<&'a str> {
    let start = prompt.find(prefix)?;
    let rest = &prompt[start + prefix.len()..];
    let end = rest.find("]]")?;
    Some(&rest[..end])
}

/// 解析离线管理 Agent 决策脚本（按终态/轮次/通用优先级匹配，避免 JSON 内嵌套字符截断）。
fn extract_manager_mock_decision(
    prompt: &str,
    env: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    if !env.contains_key("ZHUYE_FLOW_MANAGER_DECISION_FILE") {
        return None;
    }
    let round = env
        .get("ZHUYE_FLOW_MANAGER_ROUND")
        .map_or("1", String::as_str);
    let trigger = env
        .get("ZHUYE_FLOW_MANAGER_TRIGGER")
        .map_or("node_failed", String::as_str);

    let mut prefixes = Vec::new();
    if trigger == "workflow_completed" {
        prefixes.push("[[mock:manager_complete=".to_string());
    }
    prefixes.push(format!("[[mock:manager_round_{round}="));
    prefixes.push("[[mock:manager=".to_string());

    for prefix in prefixes {
        if let Some(val) = extract_tag_value(prompt, &prefix) {
            return Some(val.trim().to_string());
        }
    }
    None
}

async fn apply_mock_file_writes(inv: &HarnessInvocation) -> Result<(), HarnessError> {
    let mut rest = inv.prompt.as_str();
    let prefix = "[[mock:write:";
    while let Some(pos) = rest.find(prefix) {
        let after = &rest[pos + prefix.len()..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let spec = &after[..end];
        if let Some((rel, content)) = spec.split_once(':') {
            let rel_path = std::path::Path::new(rel.trim());
            let bad = rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| matches!(c, Component::ParentDir | Component::RootDir));
            if bad || rel.trim().is_empty() {
                return Err(HarnessError::Execution(format!(
                    "mock:write 检测到非法路径: {rel}"
                )));
            }
            let target = inv.workspace_dir.join(rel_path);
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&target, content).await?;
        }
        rest = &after[end + 2..];
    }
    Ok(())
}

#[async_trait]
impl AgentHarness for MockHarness {
    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities {
            id: "mock".to_string(),
            display_name: "离线 Mock Harness".to_string(),
            in_process: true,
            supports_streaming: true,
            supports_mcp: false,
            supports_hooks: false,
            supports_effort: false,
            supports_resume: false,
            supports_readonly: true,
            supports_tool_policy: false,
            required_env_keys: vec![],
        }
    }

    async fn health_check(&self) -> Result<(), HarnessError> {
        Ok(())
    }

    async fn execute(&self, inv: HarnessInvocation) -> Result<HarnessOutcome, HarnessError> {
        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }

        if let Some(ms_raw) = extract_tag_value(&inv.prompt, "[[mock:delay_ms=")
            && let Ok(ms) = ms_raw.trim().parse::<u64>()
        {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(ms)) => {}
                _ = inv.cancel.cancelled() => {
                    return Err(HarnessError::Cancelled);
                }
            }
        }

        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }

        apply_mock_file_writes(&inv).await?;

        // 支持离线测试动态能力扩展：仅当期望工具尚未热挂载到当前节点时触发请求，唤醒重跑后自然跳过并执行后续逻辑。
        if let Some(req_raw) = extract_tag_value(&inv.prompt, "[[mock:request_tool=")
            && let Ok(payload) =
                serde_json::from_str::<flow_protocol::CapabilityRequestPayload>(req_raw.trim())
        {
            let target_key = payload
                .reuse_existing_key
                .as_deref()
                .or(payload.desired_tool_key.as_deref());
            let already_mounted =
                target_key.is_some_and(|k| inv.toolhub_tools.iter().any(|t| t.key == k));
            if !already_mounted && let Some(cap_sink) = &inv.capability_sink {
                cap_sink.submit(payload).await?;
                return Ok(HarnessOutcome {
                    final_output: "已提交动态能力扩展请求".to_string(),
                    usage: TokenUsage {
                        input_tokens: 12,
                        output_tokens: 6,
                        ..TokenUsage::default()
                    },
                    ..Default::default()
                });
            }
        }

        // 支持离线测试直接调用已挂载的 ToolHub 工具并验证其真实输出。
        if let Some(call_raw) = extract_tag_value(&inv.prompt, "[[mock:call_toolhub=")
            && let Some((tool_key, args_raw)) = call_raw.split_once(':')
            && let Some(spec) = inv.toolhub_tools.iter().find(|t| t.key == tool_key.trim())
        {
            let input_val: serde_json::Value =
                serde_json::from_str(args_raw.trim()).unwrap_or_else(|_| serde_json::json!({}));
            let th_ctx = crate::toolhub_runtime::ToolHubExecContext {
                workspace_dir: inv.workspace_dir.clone(),
                scratch_dir: inv.scratch_dir.clone(),
                env: inv.env.clone(),
                docker_container: inv.docker_container.clone(),
                available_tools: inv
                    .toolhub_tools
                    .iter()
                    .map(|t| (t.key.clone(), t.clone()))
                    .collect(),
                available_mcps: inv
                    .mcp_servers
                    .iter()
                    .map(|m| (m.key.clone(), m.clone()))
                    .collect(),
                artifact_root_dir: inv.artifact_root_dir.clone(),
                cancel: inv.cancel.clone(),
                depth: 0,
            };
            let res = crate::toolhub_runtime::execute_toolhub_spec(spec, input_val, &th_ctx).await;
            let gate = GateResult {
                decision: if res.ok {
                    GateDecision::Pass
                } else {
                    GateDecision::Fail
                },
                reason: if res.ok {
                    format!("调用 ToolHub 工具 `{}` 成功", spec.key)
                } else {
                    res.error
                        .clone()
                        .unwrap_or_else(|| "ToolHub 工具执行失败".to_string())
                },
                summary: Some(res.output_text.clone()),
                ..Default::default()
            };
            inv.gate_sink.submit(gate).await?;
            return Ok(HarnessOutcome {
                final_output: res.output_text,
                tool_call_count: 1,
                turn_count: 1,
                duration_ms: res.duration_ms,
                ..Default::default()
            });
        }

        if let Some(mgr_json) = extract_manager_mock_decision(&inv.prompt, &inv.env) {
            if let Some(dec_path) = inv.env.get("ZHUYE_FLOW_MANAGER_DECISION_FILE") {
                let p = std::path::Path::new(dec_path);
                if let Some(parent) = p.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::write(p, mgr_json.as_bytes()).await?;
            }
            let usage = TokenUsage {
                input_tokens: 10,
                output_tokens: 5,
                ..TokenUsage::default()
            };
            let _ = inv
                .event_tx
                .send(FlowEvent::new(
                    inv.run_id,
                    Some(inv.node_id.clone()),
                    FlowEventCategory::Model,
                    "mock.manager_decided",
                    serde_json::json!({ "decision_json": mgr_json }),
                ))
                .await;
            return Ok(HarnessOutcome {
                final_output: mgr_json,
                usage,
                ..Default::default()
            });
        }

        let (decision, reason, action_required, jump_to, findings, input_schema) =
            if inv.prompt.contains("[[mock:fail]]") {
                (
                    GateDecision::Fail,
                    "mock 显式标记失败".to_string(),
                    None,
                    None,
                    vec![],
                    vec![],
                )
            } else if let Some(spec) = extract_tag_value(&inv.prompt, "[[mock:rework:") {
                let (jto, msg) = if let Some((t, m)) = spec.split_once(':') {
                    (Some(t.trim().to_string()), m.to_string())
                } else {
                    (None, spec.to_string())
                };
                (
                    GateDecision::Rework,
                    msg.clone(),
                    None,
                    jto.filter(|s| !s.is_empty()),
                    vec![GateFinding {
                        severity: Some("error".to_string()),
                        title: "Mock 触发返工".to_string(),
                        evidence: Some(msg),
                    }],
                    vec![],
                )
            } else if inv.prompt.contains("[[mock:rework]]") {
                (
                    GateDecision::Rework,
                    "mock 触发返工重做".to_string(),
                    None,
                    None,
                    vec![],
                    vec![],
                )
            } else if let Some(spec) = extract_tag_value(&inv.prompt, "[[mock:input:") {
                let (fields_raw, prompt_raw) = spec
                    .split_once(':')
                    .unwrap_or((spec, "请补充所需结构化输入"));
                let schema = fields_raw
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|name| InputFieldSpec {
                        name: name.to_string(),
                        label: name.to_string(),
                        field_type: InputFieldType::Text,
                        required: true,
                        ..Default::default()
                    })
                    .collect();
                (
                    GateDecision::Human,
                    "等待人工结构化输入".to_string(),
                    Some(prompt_raw.to_string()),
                    None,
                    vec![],
                    schema,
                )
            } else if let Some(guide) = extract_tag_value(&inv.prompt, "[[mock:human:") {
                (
                    GateDecision::Human,
                    "需要人工确认".to_string(),
                    Some(guide.to_string()),
                    None,
                    vec![],
                    vec![],
                )
            } else if inv.prompt.contains("[[mock:human]]") {
                (
                    GateDecision::Human,
                    "需要人工确认".to_string(),
                    Some("请人工核验当前节点产出".to_string()),
                    None,
                    vec![],
                    vec![],
                )
            } else {
                (
                    GateDecision::Pass,
                    "mock harness 自动裁决通过".to_string(),
                    None,
                    None,
                    vec![],
                    vec![],
                )
            };

        let route = extract_tag_value(&inv.prompt, "[[mock:route=").map_or_else(Vec::new, |raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        });

        let final_output = extract_tag_value(&inv.prompt, "[[mock:output=")
            .map_or_else(|| "mock ok".to_string(), ToString::to_string);

        let usage = extract_tag_value(&inv.prompt, "[[mock:usage=")
            .and_then(|raw| raw.split_once(','))
            .map_or(
                TokenUsage {
                    input_tokens: 1,
                    output_tokens: 1,
                    ..TokenUsage::default()
                },
                |(in_s, out_s)| TokenUsage {
                    input_tokens: in_s.trim().parse().unwrap_or(1),
                    output_tokens: out_s.trim().parse().unwrap_or(1),
                    ..TokenUsage::default()
                },
            );

        let _ = inv
            .event_tx
            .send(FlowEvent::new(
                inv.run_id,
                Some(inv.node_id.clone()),
                FlowEventCategory::Model,
                "mock.completed",
                serde_json::json!({
                    "prompt_len": inv.prompt.len(),
                    "decision": decision,
                }),
            ))
            .await;

        let _ = inv
            .event_tx
            .send(FlowEvent::new(
                inv.run_id,
                Some(inv.node_id),
                FlowEventCategory::Usage,
                "mock.usage",
                serde_json::to_value(&usage).unwrap_or(serde_json::Value::Null),
            ))
            .await;

        inv.gate_sink
            .submit(GateResult {
                decision,
                reason,
                action_required,
                summary: Some(final_output.clone()),
                jump_to,
                findings,
                route,
                input_schema,
            })
            .await?;

        Ok(HarnessOutcome {
            final_output,
            usage,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "mock_tests.rs"]
mod tests;
