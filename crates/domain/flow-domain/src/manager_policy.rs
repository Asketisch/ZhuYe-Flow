//! 工作流管理 Agent 配置校验、提示词组装、日志安全截断与决策解析校验（无 IO 纯领域逻辑）。

use std::collections::BTreeSet;

use flow_protocol::{
    ManagerDecision, ManagerDecisionAction, ManagerTrigger, NodeReportEntry, WorkflowIr,
    WorkflowManagerSpec,
};

use crate::graph::GraphValidationError;
use crate::graph_jump::{compute_predecessors, validate_jump_target};

/// 默认本地镜像缓存文件相对路径（位于既有 `.zhuye_flow_scratch` 忽略命名空间内）。
pub const MANAGER_CACHE_LOCAL_REL_PATH: &str = ".zhuye_flow_scratch/_manager/node_reports.jsonl";

/// 权威 `ArtifactBlobStore` 中 JSONL 缓存文件的相对路径。
pub const MANAGER_CACHE_BLOB_REL_PATH: &str = "_manager/node_reports.jsonl";

/// 终态管理 Agent 审批挂起使用的保留节点标识。
pub const MANAGER_NODE_ID: &str = "__manager__";

/// 校验 [`WorkflowIr`] 中的 `manager` 配置合法性。
pub fn validate_manager_spec(ir: &WorkflowIr) -> Result<(), GraphValidationError> {
    let Some(spec) = ir.manager.as_ref() else {
        return Ok(());
    };
    if !matches!(spec.on_exhausted.as_str(), "fail" | "human") {
        return Err(GraphValidationError::InvalidManagerConfig(format!(
            "不支持的 on_exhausted 策略 `{}`（可选: fail / human）",
            spec.on_exhausted
        )));
    }
    if !matches!(spec.on_manager_error.as_str(), "fail" | "human" | "ignore") {
        return Err(GraphValidationError::InvalidManagerConfig(format!(
            "不支持的 on_manager_error 策略 `{}`（可选: fail / human / ignore）",
            spec.on_manager_error
        )));
    }
    if spec.max_entry_log_chars < 200 || spec.max_entry_log_chars > 100_000 {
        return Err(GraphValidationError::InvalidManagerConfig(format!(
            "max_entry_log_chars={} 超出合法范围 [200, 100000]",
            spec.max_entry_log_chars
        )));
    }
    if spec.max_inline_cache_chars < 500 || spec.max_inline_cache_chars > 200_000 {
        return Err(GraphValidationError::InvalidManagerConfig(format!(
            "max_inline_cache_chars={} 超出合法范围 [500, 200000]",
            spec.max_inline_cache_chars
        )));
    }
    if spec.timeout_secs == Some(0) {
        return Err(GraphValidationError::InvalidManagerConfig(
            "管理 Agent timeout_secs 必须大于 0".to_string(),
        ));
    }
    Ok(())
}

/// 按字符边界安全执行头尾保留截断（保留头 35% + 尾 65%，避免多字节 UTF-8 切片 panic）。
pub fn truncate_log_head_tail(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let marker_reserve = 48usize;
    if max_chars <= marker_reserve + 10 {
        return text.chars().take(max_chars).collect();
    }
    let body_budget = max_chars - marker_reserve;
    let head_chars = (body_budget * 35) / 100;
    let tail_chars = body_budget.saturating_sub(head_chars);
    let omitted = total.saturating_sub(head_chars + tail_chars);

    let head: String = text.chars().take(head_chars).collect();
    let tail: String = text
        .chars()
        .skip(total.saturating_sub(tail_chars))
        .collect();
    format!("{head}\n...[已省略 {omitted} 字符]...\n{tail}")
}

/// 构建内联进管理 Agent Prompt 的节点汇报缓存文本（总览索引 + 预算内近期明细）。
pub fn format_cached_reports_for_prompt(
    entries: &[NodeReportEntry],
    max_inline_chars: usize,
) -> String {
    if entries.is_empty() {
        return "（暂无已完成节点的汇报缓存）".to_string();
    }

    let mut index_lines = Vec::with_capacity(entries.len());
    for e in entries {
        let handled = e
            .handled_by
            .as_deref()
            .map(|h| format!(" [handled_by={h}]"))
            .unwrap_or_default();
        index_lines.push(format!(
            "- #{seq} `{nid}` ({title}, attempt={att}, status={st}/{nst}{handled}, {ms}ms): {sum}",
            seq = e.seq,
            nid = e.node_id,
            title = e.title,
            att = e.attempt,
            st = e.status.as_str(),
            nst = e.node_status,
            ms = e.duration_ms,
            sum = truncate_log_head_tail(&e.summary, 160).replace('\n', " "),
        ));
    }
    let index_section = format!(
        "## 节点汇报总览索引（共 {} 条）\n{}",
        entries.len(),
        index_lines.join("\n")
    );

    let mut detail_budget = max_inline_chars.saturating_sub(index_section.chars().count() + 128);
    let mut detail_blocks_rev = Vec::new();
    let mut omitted_count = 0usize;

    for e in entries.iter().rev() {
        let mut block = format!(
            "### [#{seq}] {nid} ({title}) · attempt={att} · {st}\n",
            seq = e.seq,
            nid = e.node_id,
            title = e.title,
            att = e.attempt,
            st = e.status.as_str(),
        );
        if let Some(err) = &e.error {
            block.push_str(&format!("错误: {err}\n"));
        }
        if !e.artifacts.is_empty() {
            block.push_str(&format!("产物: {}\n", e.artifacts.join(", ")));
        }
        if !e.log_excerpt.trim().is_empty() {
            block.push_str(&format!("日志摘录:\n{}\n", e.log_excerpt));
        }
        let cost = block.chars().count();
        if cost <= detail_budget || detail_blocks_rev.is_empty() {
            detail_budget = detail_budget.saturating_sub(cost);
            if cost > max_inline_chars && detail_blocks_rev.is_empty() {
                detail_blocks_rev.push(truncate_log_head_tail(&block, max_inline_chars.max(400)));
            } else {
                detail_blocks_rev.push(block);
            }
        } else {
            omitted_count += 1;
        }
    }
    detail_blocks_rev.reverse();

    let mut sections = vec![index_section];
    if omitted_count > 0 {
        sections.push(format!(
            "> 提示：受上下文预算（{max_inline_chars} 字符）限制，最早 {omitted_count} 条节点的完整日志摘录未内联；完整记录位于工作区 `{MANAGER_CACHE_LOCAL_REL_PATH}`，可用只读工具按需查阅。"
        ));
    } else {
        sections.push(format!(
            "> 完整缓存文件路径：`{MANAGER_CACHE_LOCAL_REL_PATH}`"
        ));
    }
    sections.push(format!(
        "## 节点详细日志缓存\n{}",
        detail_blocks_rev.join("\n")
    ));
    sections.join("\n\n")
}

/// 组装传给管理 Agent 的完整任务提示词输入参数。
pub struct ManagerPromptInput<'a> {
    pub ir: &'a WorkflowIr,
    pub spec: &'a WorkflowManagerSpec,
    pub trigger: ManagerTrigger,
    pub round: u32,
    pub used_interventions: u32,
    pub custom_prompt: Option<&'a str>,
    pub cached_reports: &'a [NodeReportEntry],
    pub failed_node_id: Option<&'a str>,
    pub failed_error: Option<&'a str>,
    pub failed_findings_json: Option<&'a str>,
    pub run_stats_json: Option<&'a str>,
}

/// 生成管理 Agent 任务提示词（包含触发场景、预算、合法决策规范、拓扑信息与日志缓存）。
pub fn format_manager_prompt(input: ManagerPromptInput<'_>) -> String {
    let mut parts = Vec::new();
    let header = match input.trigger {
        ManagerTrigger::NodeFailed => format!(
            "# 管理 Agent 故障处置任务（第 {} 轮介入，已用 {}/{} 次）",
            input.round, input.used_interventions, input.spec.max_interventions
        ),
        ManagerTrigger::WorkflowCompleted => "# 管理 Agent 终态全量日志复盘任务".to_string(),
    };
    parts.push(header);

    if let Some(cp) = input.custom_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("## 自定义监督指令\n{cp}"));
    }

    let node_list: Vec<String> = input
        .ir
        .nodes
        .iter()
        .map(|n| format!("- `{}`: {}", n.id, n.title))
        .collect();
    parts.push(format!(
        "## 工作流概要\n- Key: `{}`\n- 名称: {}\n- 主节点:\n{}",
        input.ir.key,
        input.ir.name,
        node_list.join("\n")
    ));

    match input.trigger {
        ManagerTrigger::NodeFailed => {
            let fnid = input.failed_node_id.unwrap_or("unknown");
            let preds: Vec<String> = compute_predecessors(input.ir, fnid).into_keys().collect();
            let pred_text = if preds.is_empty() {
                "（无严格拓扑前置节点，仅可对自身重试）".to_string()
            } else {
                preds.join(", ")
            };
            let mut fail_sec = format!(
                "## 当前失败节点\n- 节点 ID: `{fnid}`\n- 错误信息: {}\n- 可合法回跳前置节点: {pred_text}",
                input.failed_error.unwrap_or("未提供详细错误"),
            );
            if let Some(fj) = input
                .failed_findings_json
                .filter(|s| !s.trim().is_empty() && s.trim() != "[]")
            {
                fail_sec.push_str(&format!("\n- 门禁/校验发现项:\n```json\n{fj}\n```"));
            }
            parts.push(fail_sec);
            parts.push(
                "## 允许的决策动作\n\
                请优先调用 `submit_manager_decision` 工具提交结构化决策（或仅输出合法 JSON）：\n\
                - `retry_node`: 原地重试失败节点（可填 `guidance` 与 `variables_patch`）\n\
                - `jump_to`: 回跳至上述前置节点（必填 `target_node_id`，可选 `workspace_policy`: `keep`/`rollback_git`、`guidance`）\n\
                - `pass_node`: 放行非阻塞失败节点继续推进下游（可选 `route`）\n\
                - `request_tool_forge`: 检测到工具或能力缺口时触发独立造工具工作流（必填 `capability_request`）\n\
                - `ask_human`: 暂停并转人工审批/输入（必填 `action_required` 或 `reason`，可选 `input_schema`）\n\
                - `fail_run`: 判定不可恢复并终止整次 Run（请在 `summary` 中给出根因分析）"
                    .to_string(),
            );
        }
        ManagerTrigger::WorkflowCompleted => {
            if let Some(stats) = input.run_stats_json {
                parts.push(format!("## 整次 Run 统计\n```json\n{stats}\n```"));
            }
            let allow_wf = if input.spec.allowed_next_workflows.is_empty() {
                "同项目任意工作流".to_string()
            } else {
                input.spec.allowed_next_workflows.join(", ")
            };
            let mut actions = vec![
                "- `complete`: 确认工作流完成，填写 `summary`（Markdown 复盘）和 `next_steps`（下一步建议列表）".to_string(),
                format!("- `trigger_workflow`: 自动触发下游工作流（必填 `next_workflow_key`，允许范围: {allow_wf}，可选 `next_workflow_inputs`）"),
                "- `request_tool_forge`: 复盘发现值得沉淀的通用工具时异步触发独立造工具工作流（必填 `capability_request`）".to_string(),
                "- `ask_human`: 挂起等待人工最终验收确认".to_string(),
            ];
            if input.spec.allow_completion_rework {
                actions.push(
                    "- `jump_to`: 发现整体质量未达标时指令从 `target_node_id` 返工重跑".to_string(),
                );
            }
            parts.push(format!(
                "## 允许的决策动作\n请优先调用 `submit_manager_decision` 工具提交结构化决策（或仅输出合法 JSON）：\n{}",
                actions.join("\n")
            ));
        }
    }

    parts.push(format_cached_reports_for_prompt(
        input.cached_reports,
        input.spec.max_inline_cache_chars,
    ));

    parts.join("\n\n")
}

/// 从管理 Agent 原始文本输出中提取并反序列化 [`ManagerDecision`]。
pub fn parse_manager_decision(raw: &str) -> Result<ManagerDecision, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("管理 Agent 输出为空".to_string());
    }
    if let Ok(dec) = serde_json::from_str::<ManagerDecision>(trimmed) {
        return Ok(dec);
    }

    // 扫描所有 Markdown 代码围栏块（支持 ```json / ```JSON / 无语言标记），避免仅看首个块而遗漏后续 JSON 决策。
    let mut cursor = trimmed;
    while let Some(open_pos) = cursor.find("```") {
        let after_open = &cursor[open_pos + 3..];
        let body_start = match after_open.find('\n') {
            Some(nl) => &after_open[nl + 1..],
            None => break,
        };
        let Some(close_pos) = body_start.find("```") else {
            break;
        };
        let candidate = body_start[..close_pos].trim();
        if let Ok(dec) = serde_json::from_str::<ManagerDecision>(candidate) {
            return Ok(dec);
        }
        cursor = &body_start[close_pos + 3..];
    }

    if let (Some(l), Some(r)) = (trimmed.find('{'), trimmed.rfind('}'))
        && l < r
    {
        let slice = &trimmed[l..=r];
        if let Ok(dec) = serde_json::from_str::<ManagerDecision>(slice) {
            return Ok(dec);
        }
    }

    Err("无法从管理 Agent 输出中解析出合法的 ManagerDecision JSON".to_string())
}

/// 校验管理 Agent 决策与触发点、工作流拓扑及白名单策略的一致性。
pub fn validate_manager_decision(
    ir: &WorkflowIr,
    spec: &WorkflowManagerSpec,
    trigger: ManagerTrigger,
    failed_node_id: Option<&str>,
    decision: &ManagerDecision,
) -> Result<(), String> {
    let enabled_ids: BTreeSet<&str> = ir
        .nodes
        .iter()
        .filter(|n| n.enabled)
        .map(|n| n.id.as_str())
        .collect();
    let all_ids: BTreeSet<&str> = ir.nodes.iter().map(|n| n.id.as_str()).collect();
    let check_enabled_target = |target: &str| -> Result<(), String> {
        if !all_ids.contains(target) {
            return Err(format!("目标节点 `{target}` 不存在"));
        }
        if !enabled_ids.contains(target) {
            return Err(format!("目标节点 `{target}` 已禁用，禁止跳转或重试"));
        }
        Ok(())
    };

    match trigger {
        ManagerTrigger::NodeFailed => {
            if !matches!(
                decision.action,
                ManagerDecisionAction::RetryNode
                    | ManagerDecisionAction::JumpTo
                    | ManagerDecisionAction::PassNode
                    | ManagerDecisionAction::AskHuman
                    | ManagerDecisionAction::FailRun
                    | ManagerDecisionAction::RequestToolForge
            ) {
                return Err(format!(
                    "节点失败场景不支持决策动作 `{}`",
                    decision.action.as_str()
                ));
            }
            if decision.action == ManagerDecisionAction::RequestToolForge {
                let req = decision
                    .capability_request
                    .as_ref()
                    .ok_or_else(|| "request_tool_forge 决策缺少 capability_request".to_string())?;
                if req.title.trim().is_empty() || req.problem_statement.trim().is_empty() {
                    return Err(
                        "request_tool_forge 的 capability_request 必须填写 title 与 problem_statement"
                            .to_string(),
                    );
                }
            }
            if decision.action == ManagerDecisionAction::JumpTo {
                let target = decision
                    .target_node_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "jump_to 决策缺少 target_node_id".to_string())?;
                check_enabled_target(target)?;
                if let Some(src) = failed_node_id {
                    // 强制校验节点配置的 allowed_jump_targets 白名单与 DAG 前置关系。
                    validate_jump_target(ir, src, target, true).map_err(|e| e.to_string())?;
                }
            }
            if matches!(
                decision.action,
                ManagerDecisionAction::RetryNode | ManagerDecisionAction::PassNode
            ) {
                let target = decision
                    .target_node_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or(failed_node_id)
                    .ok_or_else(|| "retry_node / pass_node 缺少目标节点标识".to_string())?;
                check_enabled_target(target)?;
            }
        }
        ManagerTrigger::WorkflowCompleted => match decision.action {
            ManagerDecisionAction::Complete | ManagerDecisionAction::AskHuman => {}
            ManagerDecisionAction::RequestToolForge => {
                let req = decision
                    .capability_request
                    .as_ref()
                    .ok_or_else(|| "request_tool_forge 决策缺少 capability_request".to_string())?;
                if req.title.trim().is_empty() || req.problem_statement.trim().is_empty() {
                    return Err(
                        "request_tool_forge 的 capability_request 必须填写 title 与 problem_statement"
                            .to_string(),
                    );
                }
            }
            ManagerDecisionAction::TriggerWorkflow => {
                let next_key = decision
                    .next_workflow_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "trigger_workflow 决策缺少 next_workflow_key".to_string())?;
                if !spec.allowed_next_workflows.is_empty()
                    && !spec
                        .allowed_next_workflows
                        .iter()
                        .any(|allowed| allowed == next_key)
                {
                    return Err(format!(
                        "下游工作流 `{next_key}` 不在 allowed_next_workflows 白名单内"
                    ));
                }
            }
            ManagerDecisionAction::JumpTo => {
                if !spec.allow_completion_rework {
                    return Err(
                        "当前工作流未开启 allow_completion_rework，禁止在终态发起返工回跳"
                            .to_string(),
                    );
                }
                let target = decision
                    .target_node_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "终态 jump_to 决策缺少 target_node_id".to_string())?;
                check_enabled_target(target)?;
            }
            other => {
                return Err(format!("工作流结束场景不支持决策动作 `{}`", other.as_str()));
            }
        },
    }

    Ok(())
}
