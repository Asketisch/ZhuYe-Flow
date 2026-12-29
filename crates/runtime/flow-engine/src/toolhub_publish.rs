#![deny(warnings)]
//! ToolHub L4 持久化节点执行器：`toolhub_publish`（原子发布入库）与 `toolhub_bind`（复用绑定已有工具）。

use std::collections::BTreeMap;
use std::path::Path;

use flow_domain::validate_toolhub_spec;
use flow_nodes::toolhub::load_toolhub_manifest_from_workspace;
use flow_protocol::{
    FlowEventCategory, GateDecision, GateResult, NodeRunStatus, NodeSpec, TokenUsage,
    ToolRuntimeSpec,
};
use flow_storage::{RunRow, UpsertToolHubParams};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::node_exec::SingleNodeOutcome;
use crate::state::emit_flow_event;
use crate::{EngineError, WorkflowEngine};

/// 执行 L4 持久化节点 `executor = "toolhub_publish"`：将沙箱验证通过的工具原子发布入 ToolHub。
#[allow(clippy::too_many_arguments)]
pub async fn execute_toolhub_publish_node(
    engine: &WorkflowEngine,
    run: &RunRow,
    _node: &NodeSpec,
    rendered_config: &Value,
    prompt_vars: &BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    workspace_dir: &Path,
    git_head_sha: Option<String>,
) -> Result<SingleNodeOutcome, EngineError> {
    let manifest_rel = rendered_config
        .get("manifest_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            prompt_vars
                .get("desired_tool_key")
                .and_then(|v| v.as_str())
                .map(|k| format!(".toolhub-build/{}/tool.toml", k.trim()))
        })
        .unwrap_or_else(|| ".toolhub-build/tool.toml".to_string());

    let (mut spec, manifest_full) =
        load_toolhub_manifest_from_workspace(workspace_dir, &manifest_rel)
            .await
            .map_err(|e| EngineError::Execution(e.to_string()))?;

    let mut artifact_uri: Option<String> = None;
    let mut artifact_sha256: Option<String> = None;
    if let ToolRuntimeSpec::Wasm {
        artifact_uri: raw_uri,
        sha256,
        ..
    } = &mut spec.runtime
        && !raw_uri.starts_with("local://")
    {
        if let Err(e) = flow_domain::validate_wasm_artifact_uri(raw_uri) {
            return Err(EngineError::Domain(format!(
                "待发布 ToolHub WASM artifact_uri 校验失败: {e}"
            )));
        }
        let manifest_dir = manifest_full.parent().unwrap_or(workspace_dir);
        let candidate = flow_harness::host_exec::resolve_contained_file(workspace_dir, raw_uri)
            .or_else(|_| {
                let rel_from_manifest = manifest_dir
                    .strip_prefix(workspace_dir)
                    .unwrap_or_else(|_| std::path::Path::new(""));
                let combined = rel_from_manifest
                    .join(raw_uri.as_str())
                    .to_string_lossy()
                    .replace('\\', "/");
                flow_harness::host_exec::resolve_contained_file(workspace_dir, &combined)
            })
            .map_err(|e| EngineError::Domain(format!("读取待发布 WASM 产物越权或失败: {e}")))?;
        let bytes = tokio::fs::read(&candidate).await.map_err(|e| {
            EngineError::Execution(format!(
                "读取待发布 WASM 产物 `{}` 失败: {e}",
                candidate.display()
            ))
        })?;
        let mut h = Sha256::new();
        h.update(&bytes);
        let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if !sha256.trim().is_empty() && !sha256.eq_ignore_ascii_case(&digest) {
            return Err(EngineError::Domain(format!(
                "WASM 产物发布前 SHA-256 不一致: manifest={}, actual={digest}",
                sha256
            )));
        }
        let rel_blob = format!("toolhub/{}/{}.wasm", spec.key, spec.version);
        let (uri, stored_sha) = engine
            .storage()
            .blob_store()
            .put_bytes(run.id, &rel_blob, &bytes)
            .await?;
        *raw_uri = uri.clone();
        *sha256 = stored_sha.clone();
        artifact_uri = Some(uri);
        artifact_sha256 = Some(stored_sha);
    }

    let governance = match run.project_id {
        Some(pid) => Some(engine.storage().toolhub().get_policy(pid).await?),
        None => None,
    };
    if let Err(errs) = validate_toolhub_spec(&spec, governance.as_ref()) {
        return Err(EngineError::Domain(format!(
            "待发布 ToolHub 工具未通过安全/契约终检: {}",
            errs.join("; ")
        )));
    }
    let source_context = [
        prompt_vars
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(""),
        prompt_vars
            .get("problem_statement")
            .and_then(Value::as_str)
            .unwrap_or(""),
        prompt_vars
            .get("desired_tool_key")
            .and_then(Value::as_str)
            .unwrap_or(""),
        spec.key.as_str(),
    ]
    .join(" ");
    for (field, candidate) in [
        ("name", spec.name.as_str()),
        ("description", spec.description.as_str()),
    ] {
        if let Some(fam) =
            zhuye_skills::script_guard::detect_unexpected_script_drift(candidate, &source_context)
        {
            return Err(EngineError::Domain(format!(
                "待发布 ToolHub 工具 `{}` 的 {field} 检测到异常文字体系漂移（{}），已阻断发布",
                spec.key,
                fam.as_str()
            )));
        }
    }

    let test_report =
        tokio::fs::read_to_string(workspace_dir.join("artifacts/tool_test_report.json"))
            .await
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or_else(|| json!({}));

    let changelog = rendered_config
        .get("changelog")
        .and_then(|v| v.as_str())
        .unwrap_or("由 builtin-tool-forge 独立工作流审核验证并自动发布");

    let saved = engine
        .storage()
        .toolhub()
        .upsert_tool_and_version(UpsertToolHubParams {
            project_id: run.project_id,
            spec: &spec,
            artifact_uri: artifact_uri.as_deref(),
            artifact_sha256: artifact_sha256.as_deref(),
            test_report,
            changelog,
            source_run_id: Some(run.id),
            actor_id: run.triggered_by,
            is_builtin: false,
            publish_now: true,
        })
        .await?;

    if let Some(req_id) = prompt_vars
        .get("request_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        let _ = engine
            .storage()
            .capability_requests()
            .mark_resolved(
                req_id,
                "completed",
                Some(&saved.key),
                Some(&saved.latest_version),
                Some("独立造工具工作流已通过全部校验并发布至内置 ToolHub"),
            )
            .await;
    }

    emit_flow_event(
        engine.storage(),
        run.id,
        None,
        FlowEventCategory::Control,
        "toolhub.published",
        json!({
            "tool_id": saved.id,
            "tool_key": saved.key,
            "version": saved.latest_version,
            "runtime_kind": saved.runtime_kind,
        }),
    )
    .await;

    let outputs = BTreeMap::from([
        ("tool_id".to_string(), json!(saved.id)),
        ("tool_key".to_string(), json!(saved.key)),
        ("tool_version".to_string(), json!(saved.latest_version)),
        ("runtime_kind".to_string(), json!(saved.runtime_kind)),
    ]);
    Ok(SingleNodeOutcome {
        status: NodeRunStatus::Succeeded,
        outputs,
        promoted,
        gate_result: Some(GateResult {
            decision: GateDecision::Pass,
            reason: format!(
                "已发布 ToolHub 工具 `{}@{}`",
                saved.key, saved.latest_version
            ),
            ..Default::default()
        }),
        usage: TokenUsage::default(),
        error: None,
        artifacts_json: BTreeMap::new(),
        git_head_sha,
    })
}

/// 执行 L4 节点 `executor = "toolhub_bind"`：当需求审核判定复用已有工具时更新需求单。
pub async fn execute_toolhub_bind_node(
    engine: &WorkflowEngine,
    run: &RunRow,
    rendered_config: &Value,
    prompt_vars: &BTreeMap<String, Value>,
    promoted: BTreeMap<String, Value>,
    git_head_sha: Option<String>,
) -> Result<SingleNodeOutcome, EngineError> {
    let tool_key = rendered_config
        .get("tool_key")
        .and_then(|v| v.as_str())
        .or_else(|| {
            prompt_vars
                .get("_artifacts_json")
                .and_then(|v| v.get("requirement_review"))
                .and_then(|v| v.get("reuse_tool_key"))
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            EngineError::Domain(
                "toolhub_bind 缺少复用目标 tool_key 或 requirement_review.reuse_tool_key"
                    .to_string(),
            )
        })?;

    let row = engine
        .storage()
        .toolhub()
        .get_by_key(run.project_id, tool_key)
        .await?
        .ok_or_else(|| EngineError::Domain(format!("复用 ToolHub 工具 `{tool_key}` 不存在")))?;

    if let Some(req_id) = prompt_vars
        .get("request_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        let _ = engine
            .storage()
            .capability_requests()
            .mark_resolved(
                req_id,
                "reused",
                Some(&row.key),
                row.published_version
                    .as_deref()
                    .or(Some(&row.latest_version)),
                Some("需求审核判定直接复用 ToolHub 已有稳定工具"),
            )
            .await;
    }

    Ok(SingleNodeOutcome {
        status: NodeRunStatus::Succeeded,
        outputs: BTreeMap::from([
            ("tool_key".to_string(), json!(row.key)),
            ("tool_version".to_string(), json!(row.latest_version)),
            ("reused".to_string(), json!(true)),
        ]),
        promoted,
        gate_result: Some(GateResult {
            decision: GateDecision::Pass,
            reason: format!(
                "已绑定复用 ToolHub 工具 `{}@{}`",
                row.key, row.latest_version
            ),
            ..Default::default()
        }),
        usage: TokenUsage::default(),
        error: None,
        artifacts_json: BTreeMap::new(),
        git_head_sha,
    })
}

/// 当 Run 因直接命中 ToolHub 已有工具进入 `waiting_capability` 时，立即热加载并唤醒续跑。
pub async fn reconcile_hot_reuse_wakeup(engine: &WorkflowEngine, run: &RunRow) {
    let Ok(node_runs) = engine.storage().runs().list_node_runs(run.id).await else {
        return;
    };
    let Some(nr) = node_runs
        .into_iter()
        .rev()
        .find(|n| n.status == NodeRunStatus::WaitingCapability.as_str())
    else {
        return;
    };
    let Some(raw_spec) = nr.outputs.get("_hot_reuse_tool_spec").cloned() else {
        return;
    };
    let Ok(spec) = serde_json::from_value::<flow_protocol::ToolHubSpec>(raw_spec) else {
        return;
    };
    let guidance = nr
        .outputs
        .get("_hot_reuse_guidance")
        .and_then(|v| v.as_str())
        .unwrap_or("已热挂载 ToolHub 已有稳定工具，请立即调用该工具继续任务。");

    if let Ok(true) = engine
        .storage()
        .capability_requests()
        .resume_waiting_capability_run(run.id, &nr.node_id, &spec, guidance)
        .await
    {
        emit_flow_event(
            engine.storage(),
            run.id,
            Some(&nr.node_id),
            FlowEventCategory::Control,
            "capability.resumed_with_tool",
            json!({
                "tool_key": spec.key,
                "tool_version": spec.version,
                "reused": true,
            }),
        )
        .await;
        let _ = engine.storage().event_bus().notify_run_queued().await;
    }
}

/// 处理管理 Agent 返回的 `ManagerDecisionAction::RequestToolForge` 决策。
#[allow(clippy::too_many_arguments)]
pub async fn handle_manager_request_tool_forge(
    engine: &WorkflowEngine,
    run: &RunRow,
    snapshot: &flow_protocol::WorkflowSnapshot,
    state: &mut crate::state::RunRuntimeState,
    target_node_id: &str,
    attempt: i32,
    decision: &flow_protocol::ManagerDecision,
) -> Result<crate::manager_actions::ManagerLoopDirective, EngineError> {
    let req = decision.capability_request.clone().ok_or_else(|| {
        EngineError::Domain("管理 Agent 选择 request_tool_forge 但缺少 capability_request".into())
    })?;
    let node = snapshot
        .workflow
        .nodes
        .iter()
        .find(|n| n.id == target_node_id)
        .cloned()
        .unwrap_or_else(|| NodeSpec {
            id: target_node_id.to_string(),
            title: target_node_id.to_string(),
            kind: flow_protocol::NodeKind::Join,
            enabled: true,
            config: BTreeMap::new(),
            inject_variables: BTreeMap::new(),
            skip_condition: None,
            artifact_outputs: vec![],
            join_rule: Default::default(),
            policy: Default::default(),
            ui: None,
            interaction: Default::default(),
            sandbox: None,
        });

    let outcome = crate::capability_forge::handle_capability_request(
        engine,
        run,
        snapshot,
        &node,
        attempt,
        req,
        BTreeMap::new(),
        BTreeMap::new(),
        TokenUsage::default(),
        BTreeMap::new(),
        None,
        &state.variables,
    )
    .await?;

    match outcome.status {
        NodeRunStatus::WaitingCapability => {
            let tracker = state.nodes.entry(target_node_id.to_string()).or_default();
            tracker.status = NodeRunStatus::WaitingCapability;
            tracker.outputs = outcome.outputs.clone();
            tracker.gate_result = outcome.gate_result.clone();
            crate::state::persist_node_run_full(
                engine.storage(),
                run.id,
                target_node_id,
                attempt.max(1),
                tracker.rework_count,
                NodeRunStatus::WaitingCapability,
                false,
                Some("during"),
                tracker.git_head_sha.as_deref(),
                &tracker.outputs,
                tracker.gate_result.as_ref(),
                None,
                &tracker.usage,
                None,
                None,
                None,
            )
            .await?;
            Ok(crate::manager_actions::ManagerLoopDirective::Suspend(
                flow_protocol::RunStatus::WaitingCapability,
            ))
        }
        NodeRunStatus::Succeeded => {
            Ok(crate::manager_actions::ManagerLoopDirective::FinishSucceeded)
        }
        _ => Ok(crate::manager_actions::ManagerLoopDirective::Fail(
            outcome
                .error
                .unwrap_or_else(|| "管理 Agent 触发造工具工作流失败".to_string()),
        )),
    }
}

/// 将项目可见的已启用只读知识库连接器摘要追加至 Agent 提示词末尾。
pub(crate) async fn append_knowledge_connectors_prompt(
    storage: &flow_storage::PgStorage,
    project_id: Option<Uuid>,
    triggered_by: Option<Uuid>,
    augmented: &mut String,
) {
    if let Ok(connectors) = storage
        .knowledge()
        .list_connectors(project_id, triggered_by)
        .await
    {
        let active: Vec<String> = connectors
            .into_iter()
            .filter(|c| c.enabled)
            .take(8)
            .map(|c| {
                format!(
                    "- {} [{}]: {} (kb_id={})",
                    c.name, c.provider, c.description, c.kb_id
                )
            })
            .collect();
        if !active.is_empty() {
            augmented.push_str(&format!(
                "\n\n# 可用只读知识库上下文连接器\n{}",
                active.join("\n")
            ));
        }
    }
}
