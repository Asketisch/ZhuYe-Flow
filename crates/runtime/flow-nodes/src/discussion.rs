#![deny(warnings)]
//! 多子代理讨论与主代理定论节点执行器（`kind = "discussion"`）。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_domain::render_str_strict;
use flow_harness::zhuye_discussion::{DiscussionRunRequest, run_discussion_with_lead};
use flow_protocol::{GateDecision, GateResult, NodeKind, NodeSpec, ToolHubCatalogEntry};
use serde_json::json;

use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_workspace_rel_path};

/// 多子代理讨论节点执行器。
pub struct DiscussionNodeExecutor;

#[async_trait]
impl NodeExecutor for DiscussionNodeExecutor {
    fn kind(&self) -> &'static str {
        "discussion"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let NodeKind::Discussion {
            topic,
            mode,
            max_rounds,
            consensus_window,
            judge,
            participants,
            lead,
            output_artifact,
            verdict_artifact,
        } = &node.kind
        else {
            return Err(NodeError::InvalidConfig(format!(
                "节点 {} 不是 Discussion 节点",
                node.id
            )));
        };

        let rendered_topic = render_str_strict(topic, &ctx.workflow_vars)
            .map_err(|e| NodeError::InvalidConfig(format!("讨论议题模板渲染失败: {e}")))?;

        let mut resolved_participants = Vec::with_capacity(participants.len());
        for p in participants {
            let mut copy = p.clone();
            if let Some(rk) = p.role_ref.as_deref()
                && let Some(role) = ctx.snapshot.roles.get(rk)
            {
                if copy.system_prompt.is_none() && !role.prompt.trim().is_empty() {
                    copy.system_prompt = Some(role.prompt.clone());
                }
                if copy.model.is_none() {
                    copy.model = role.default_model.clone();
                }
                if copy.allowed_tools.is_empty() && !role.allowed_tools.is_empty() {
                    copy.allowed_tools = role.allowed_tools.clone();
                }
                if copy.allowed_skills.is_empty() && !role.skills.is_empty() {
                    copy.allowed_skills = role.skills.clone();
                }
            }
            resolved_participants.push(copy);
        }

        let mut resolved_lead = lead.clone();
        if let Some(ref mut l) = resolved_lead
            && let Some(rk) = l.role_ref.as_deref()
            && let Some(role) = ctx.snapshot.roles.get(rk)
        {
            if l.system_prompt.is_none() && !role.prompt.trim().is_empty() {
                l.system_prompt = Some(role.prompt.clone());
            }
            if l.model.is_none() {
                l.model = role.default_model.clone();
            }
        }

        let toolhub_catalog: Vec<ToolHubCatalogEntry> = ctx
            .snapshot
            .toolhub_tools
            .values()
            .map(ToolHubCatalogEntry::from)
            .collect();
        let model_hint = resolved_lead
            .as_ref()
            .and_then(|l| l.model.clone())
            .or_else(|| {
                ctx.rendered_config
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            })
            .or_else(|| ctx.env.get("ZHUYE_FLOW_DEFAULT_MODEL").cloned());

        let outcome = run_discussion_with_lead(DiscussionRunRequest {
            run_id: ctx.run_id,
            node_id: node.id.clone(),
            topic: rendered_topic,
            mode: *mode,
            max_rounds: *max_rounds,
            consensus_window: *consensus_window,
            judge: *judge,
            participants: resolved_participants,
            lead: resolved_lead,
            workspace_dir: ctx.workspace_dir.clone(),
            scratch_dir: ctx.scratch_dir.join("nodes").join(&node.id),
            toolhub_catalog,
            env: ctx.env.clone(),
            model_hint,
            event_tx: ctx.event_tx.clone(),
            cancel: ctx.cancel.clone(),
        })
        .await
        .map_err(|e| NodeError::Execution(e.to_string()))?;

        let transcript_rel = output_artifact
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("artifacts/discussion_transcript.md");
        let verdict_rel = verdict_artifact
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("artifacts/council_verdict.json");

        let transcript_path = resolve_workspace_rel_path(&ctx.workspace_dir, transcript_rel)?;
        let verdict_path = resolve_workspace_rel_path(&ctx.workspace_dir, verdict_rel)?;
        if let Some(parent) = transcript_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if let Some(parent) = verdict_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&transcript_path, outcome.transcript.as_bytes()).await?;
        let verdict_json = serde_json::to_value(&outcome.verdict).unwrap_or_else(|_| json!({}));
        tokio::fs::write(
            &verdict_path,
            serde_json::to_vec_pretty(&verdict_json).unwrap_or_default(),
        )
        .await?;

        let decision_str = outcome.verdict.decision.as_str().to_string();
        let mut outputs = BTreeMap::new();
        outputs.insert("decision".to_string(), json!(decision_str));
        outputs.insert("verdict".to_string(), verdict_json);
        outputs.insert("transcript_path".to_string(), json!(transcript_rel));
        outputs.insert("verdict_path".to_string(), json!(verdict_rel));
        if let Some(ref k) = outcome.verdict.recommended_tool_key {
            outputs.insert("recommended_tool_key".to_string(), json!(k));
        }
        if let Some(rt) = outcome.verdict.recommended_runtime {
            outputs.insert("recommended_runtime".to_string(), json!(rt.as_str()));
        }

        Ok(NodeOutput {
            outputs,
            gate_result: Some(GateResult {
                decision: GateDecision::Pass,
                reason: outcome.verdict.summary.clone(),
                summary: Some(outcome.verdict.rationale.clone()),
                route: vec![decision_str],
                ..Default::default()
            }),
            usage: outcome.usage,
            capability_request: None,
            subflow_request: None,
        })
    }
}
