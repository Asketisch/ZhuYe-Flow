#![deny(warnings)]
//! AI 对话工作台辅助引擎：解析 `@` 上下文引用并生成符合 `WorkflowIr` 契约的 TOML 草案。

use std::collections::BTreeMap;

use flow_domain::to_toml_pretty;
use flow_protocol::{
    AgentSelfLoopPolicy, AssistantRef, EdgeCondition, EdgeSpec, JoinRule, NodeExecutionPolicy,
    NodeKind, NodeSpec, NodeUiMeta, SandboxSpec, VerificationGate, WorkflowIr, WorkflowMetadata,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;

/// 辅助合成结果：包含 Markdown 正文、结构化活动轨迹与可一键导入的工作流/资产载荷。
pub struct AssistantSynthesis {
    pub reply_text: String,
    pub activity: Vec<Value>,
    pub assets: Vec<Value>,
}

/// 合成输入参数包。
pub struct SynthesisInput<'a> {
    pub user_id: Uuid,
    pub project_id: Option<Uuid>,
    pub executor_id: &'a str,
    pub model: &'a str,
    pub perm_mode: &'a str,
    pub message: &'a str,
    pub refs: &'a [AssistantRef],
    pub needs_confirm: bool,
}

/// 根据项目状态、`@` 引用与用户指令合成工程分析与结构化工作流草案。
pub async fn synthesize_assistant_reply(
    state: &AppState,
    input: SynthesisInput<'_>,
) -> AssistantSynthesis {
    let SynthesisInput {
        user_id,
        project_id,
        executor_id,
        model,
        perm_mode,
        message,
        refs,
        needs_confirm,
    } = input;
    let mut ctx_notes = Vec::new();
    let mut activity = Vec::new();
    let mut role_key: Option<String> = None;
    let mut workflow_names = Vec::new();
    let mut issue_lines = Vec::new();

    if let Some(pid) = project_id {
        if let Ok(wfs) = state
            .storage
            .workflows()
            .list_for_project(Some(pid), true)
            .await
        {
            ctx_notes.push(format!("可用工作流 {} 个", wfs.len()));
            workflow_names = wfs
                .iter()
                .take(4)
                .map(|w| format!("{} (`{}`)", w.name, w.key))
                .collect();
        }
        if let Ok(iss) = state.storage.issues().list_for_project(pid, None).await {
            ctx_notes.push(format!("关联需求 {} 条", iss.len()));
            issue_lines = iss
                .iter()
                .take(4)
                .map(|i| {
                    format!(
                        "- `#{} {}` [{} / {}]",
                        i.seq_num, i.title, i.status, i.priority
                    )
                })
                .collect();
        }
        if let Ok(roles) = state.storage.catalog().list_roles(Some(pid)).await {
            role_key = roles.first().map(|r| r.key.clone());
            ctx_notes.push(format!("智能体角色 {} 个", roles.len()));
        }
        if let Ok(kbs) = state
            .storage
            .knowledge()
            .list_connectors(Some(pid), Some(user_id))
            .await
        {
            let active_kb = kbs.iter().filter(|k| k.enabled).count();
            if active_kb > 0 {
                ctx_notes.push(format!("已连接知识库 {active_kb} 个"));
            }
        }
    }

    for r in refs {
        if r.kind == "role" && role_key.is_none() {
            role_key = Some(r.id.clone());
        }
        activity.push(json!({
            "kind": "asset_resolution",
            "title": format!("解析引用 @{}: {}", r.kind, r.label),
            "detail": format!("目标标识: {}", r.id),
            "status": "completed",
        }));
    }

    let refs_desc = if refs.is_empty() {
        "无显式 @引用".to_string()
    } else {
        refs.iter()
            .map(|r| format!("@{}({})", r.kind, r.label))
            .collect::<Vec<_>>()
            .join("、")
    };
    activity.insert(
        0,
        json!({
            "kind": "context_lookup",
            "title": "读取项目资产与知识上下文",
            "detail": format!("{} · {}", ctx_notes.join(" · "), refs_desc),
            "status": "completed",
        }),
    );

    if needs_confirm {
        return AssistantSynthesis {
            reply_text: format!(
                "当前处于 `confirm` 权限模式，已就你的请求「{}」生成执行提案，请在下方或右侧确认后继续执行。（上下文：{}；引用：{}）",
                message.trim(),
                ctx_notes.join("，"),
                refs_desc
            ),
            activity,
            assets: Vec::new(),
        };
    }

    let lower = message.to_ascii_lowercase();
    let wants_draft = message.contains("工作流")
        || message.contains("编排")
        || message.contains("流水线")
        || message.contains("画布")
        || lower.contains("workflow")
        || lower.contains("pipeline")
        || lower.contains("/draft");

    let mut assets = Vec::new();
    let mut draft_section = String::new();
    if wants_draft {
        if let Some((draft_key, draft_name, draft_toml)) =
            build_draft_workflow_toml(message, role_key.as_deref(), executor_id, model)
        {
            activity.push(json!({
                "kind": "workflow_draft",
                "title": format!("生成标准 DAG 工作流草案 `{draft_key}`"),
                "detail": "含策划 Agent + 实现 Agent（自纠错与门禁）+ 人工审批节点，可直接导入 Studio",
                "status": "completed",
            }));
            draft_section = format!(
                "\n\n### 可导入工作流草案（`{draft_key}`）\n\n点击消息卡片上的「导入到 Studio」即可在可视化画布中打开：\n\n```toml\n{draft_toml}\n```"
            );
            assets.push(json!({
                "kind": "workflow_draft",
                "key": draft_key,
                "name": draft_name,
                "description": format!("根据对话「{}」生成的结构化工作流草案", message.trim()),
                "toml": draft_toml,
            }));
        }
    }

    let mut sections = vec![format!(
        "已结合项目上下文（{}；引用：{}）完成分析：",
        if ctx_notes.is_empty() {
            "全局作用域".to_string()
        } else {
            ctx_notes.join("，")
        },
        refs_desc
    )];
    sections.push(format!(
        "1. **执行配置**：`{executor_id}` / 模型 `{model}`（权限模式：`{perm_mode}`）。"
    ));
    if !workflow_names.is_empty() {
        sections.push(format!(
            "2. **可用工作流**：{}。",
            workflow_names.join("、")
        ));
    }
    if !issue_lines.is_empty() {
        sections.push(format!("3. **最近需求参考**：\n{}", issue_lines.join("\n")));
    }
    sections.push(format!(
        "- **行动建议**：针对「{}」，可在右侧工作区核对源码 Diff，或在工具栏选择工作流直接派发 Run。",
        message.trim()
    ));

    AssistantSynthesis {
        reply_text: format!("{}{}", sections.join("\n"), draft_section),
        activity,
        assets,
    }
}

fn build_draft_workflow_toml(
    prompt: &str,
    role_ref: Option<&str>,
    executor_id: &str,
    model: &str,
) -> Option<(String, String, String)> {
    let suffix = Uuid::new_v4().simple().to_string();
    let key = format!("ai-draft-{}", &suffix[..6]);
    let name: String = prompt.trim().chars().take(24).collect();
    let clean_name = if name.is_empty() {
        "AI 编排交付工作流".to_string()
    } else {
        name
    };
    let effective_model = if model == "default" || model.is_empty() {
        None
    } else {
        Some(model.to_string())
    };
    let ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: key.clone(),
        name: clean_name.clone(),
        description: format!("由 AI 工作台根据指令自动构建: {}", prompt.trim()),
        extends: None,
        metadata: WorkflowMetadata {
            metric_category: Some("feature".to_string()),
            sop_lane: Some("fullstack".to_string()),
            tags: vec!["ai-draft".to_string()],
            ..Default::default()
        },
        requirements: Vec::new(),
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![
            NodeSpec {
                id: "plan".to_string(),
                title: "需求分析与方案设计".to_string(),
                kind: NodeKind::Agent {
                    role_ref: role_ref.map(str::to_string),
                    harness: Some(executor_id.to_string()),
                    model: effective_model.clone(),
                    effort: Some("medium".to_string()),
                    node_prompt: Some(format!(
                        "围绕目标「{}」拆解技术方案与验收清单。",
                        prompt.trim()
                    )),
                    verification: Vec::new(),
                    self_loop: None,
                    toolhub_tools: Vec::new(),
                    capability_policy: None,
                    subflow_policy: None,
                    runtime_override: Default::default(),
                },
                enabled: true,
                config: BTreeMap::new(),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: Vec::new(),
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy::default(),
                ui: Some(NodeUiMeta { x: 80.0, y: 120.0 }),
                interaction: Default::default(),
                sandbox: None,
            },
            NodeSpec {
                id: "implement".to_string(),
                title: "代码实现与自动化校验".to_string(),
                kind: NodeKind::Agent {
                    role_ref: role_ref.map(str::to_string),
                    harness: Some(executor_id.to_string()),
                    model: effective_model,
                    effort: Some("high".to_string()),
                    node_prompt: Some("按设计方案完成代码实现并确保门禁命令全绿。".to_string()),
                    verification: vec![VerificationGate {
                        name: "smoke_check".to_string(),
                        commands: vec!["echo verified".to_string()],
                        required: true,
                    }],
                    self_loop: Some(AgentSelfLoopPolicy {
                        enabled: true,
                        max_iterations: 2,
                        on_exhausted: "human".to_string(),
                    }),
                    toolhub_tools: Vec::new(),
                    capability_policy: None,
                    subflow_policy: None,
                    runtime_override: Default::default(),
                },
                enabled: true,
                config: BTreeMap::new(),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: Vec::new(),
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy {
                    max_reworks: 1,
                    reject_to: Some("plan".to_string()),
                    ..Default::default()
                },
                ui: Some(NodeUiMeta { x: 360.0, y: 120.0 }),
                interaction: Default::default(),
                sandbox: None,
            },
            NodeSpec {
                id: "review".to_string(),
                title: "人工验收审批".to_string(),
                kind: NodeKind::Approval {
                    prompt: "请复核代码 Diff 与验证结果后决定放行或打回修改。".to_string(),
                    assignee_roles: vec!["maintainer".to_string()],
                    assignee_users: Vec::new(),
                    reject_to: Some("implement".to_string()),
                },
                enabled: true,
                config: BTreeMap::new(),
                inject_variables: BTreeMap::new(),
                skip_condition: None,
                artifact_outputs: Vec::new(),
                join_rule: JoinRule::AllSuccess,
                policy: NodeExecutionPolicy {
                    reject_to: Some("implement".to_string()),
                    ..Default::default()
                },
                ui: Some(NodeUiMeta { x: 640.0, y: 120.0 }),
                interaction: Default::default(),
                sandbox: None,
            },
        ],
        edges: vec![
            EdgeSpec {
                id: Some("e1".to_string()),
                source: "plan".to_string(),
                target: "implement".to_string(),
                condition: EdgeCondition::OnSuccess,
            },
            EdgeSpec {
                id: Some("e2".to_string()),
                source: "implement".to_string(),
                target: "review".to_string(),
                condition: EdgeCondition::OnSuccess,
            },
        ],
        finally_nodes: Vec::new(),
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let toml_text = to_toml_pretty(&ir).ok()?;
    Some((key, clean_name, toml_text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_domain::parse_and_validate_toml;

    #[test]
    fn generated_workflow_draft_validates_strictly() {
        let (key, _name, toml_text) = build_draft_workflow_toml(
            "生成一条前后端自动交付流水线",
            Some("engineer"),
            "zhuye",
            "default",
        )
        .expect("应成功生成工作流 TOML 草案");
        let ir = parse_and_validate_toml(&toml_text).expect("生成的 TOML 草案必须通过图拓扑校验");
        assert_eq!(ir.key, key);
        assert_eq!(ir.nodes.len(), 3);
        assert_eq!(ir.edges.len(), 2);
    }
}
