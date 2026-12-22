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
use chrono::Utc;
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
                .send(FlowEvent {
                    seq: 0,
                    run_id: inv.run_id,
                    node_id: Some(inv.node_id.clone()),
                    category: FlowEventCategory::Model,
                    event_type: "mock.manager_decided".to_string(),
                    payload: serde_json::json!({ "decision_json": mgr_json }),
                    timestamp: Utc::now(),
                })
                .await;
            return Ok(HarnessOutcome {
                final_output: mgr_json,
                usage,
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
            .send(FlowEvent {
                seq: 0,
                run_id: inv.run_id,
                node_id: Some(inv.node_id.clone()),
                category: FlowEventCategory::Model,
                event_type: "mock.completed".to_string(),
                payload: serde_json::json!({
                    "prompt_len": inv.prompt.len(),
                    "decision": decision,
                }),
                timestamp: Utc::now(),
            })
            .await;

        let _ = inv
            .event_tx
            .send(FlowEvent {
                seq: 0,
                run_id: inv.run_id,
                node_id: Some(inv.node_id),
                category: FlowEventCategory::Usage,
                event_type: "mock.usage".to_string(),
                payload: serde_json::to_value(&usage).unwrap_or(serde_json::Value::Null),
                timestamp: Utc::now(),
            })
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
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    use super::*;
    use crate::MemoryGateSink;

    fn make_inv(prompt: &str, ws: std::path::PathBuf) -> (HarnessInvocation, Arc<MemoryGateSink>) {
        let sink = Arc::new(MemoryGateSink::new());
        let (tx, _rx) = mpsc::channel(32);
        let inv = HarnessInvocation {
            run_id: Uuid::new_v4(),
            node_id: "n1".to_string(),
            prompt: prompt.to_string(),
            workspace_dir: ws.clone(),
            scratch_dir: ws.join(".scratch"),
            model: Some("mock".to_string()),
            effort: None,
            role: None,
            readonly: false,
            skills: vec![],
            mcp_servers: vec![],
            rules: vec![],
            docker_container: None,
            workflow_vars: BTreeMap::new(),
            env: BTreeMap::new(),
            gate_sink: sink.clone(),
            event_tx: tx,
            cancel: CancellationToken::new(),
        };
        (inv, sink)
    }

    #[tokio::test]
    async fn mock_routes_writes_and_reports_usage() {
        let dir = tempfile::tempdir().unwrap();
        let (inv, sink) = make_inv(
            "执行任务 [[mock:write:out/hello.txt:world]] [[mock:route=fast,docs]] [[mock:output=done]] [[mock:usage=120,45]]",
            dir.path().to_path_buf(),
        );
        let out = MockHarness::new().execute(inv).await.unwrap();
        assert_eq!(out.final_output, "done");
        assert_eq!(out.usage.input_tokens, 120);
        assert_eq!(out.usage.output_tokens, 45);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("out/hello.txt")).unwrap(),
            "world"
        );
        let gate = sink.take().unwrap();
        assert_eq!(gate.decision, GateDecision::Pass);
        assert_eq!(gate.route, vec!["fast", "docs"]);
    }

    #[tokio::test]
    async fn mock_rework_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let (inv, sink) = make_inv("[[mock:rework:单测失败]]", dir.path().to_path_buf());
        MockHarness::new().execute(inv).await.unwrap();
        let gate = sink.take().unwrap();
        assert_eq!(gate.decision, GateDecision::Rework);
        assert_eq!(gate.reason, "单测失败");
        assert_eq!(gate.findings.len(), 1);

        let (inv2, _) = make_inv("[[mock:delay_ms=5000]]", dir.path().to_path_buf());
        let cancel = inv2.cancel.clone();
        let h = tokio::spawn(async move { MockHarness::new().execute(inv2).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
        assert!(matches!(h.await.unwrap(), Err(HarnessError::Cancelled)));
    }
}
