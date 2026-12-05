//! 六维度确定性 Run 质量评估与优化提案生成器。

use std::collections::BTreeMap;

use flow_protocol::{RunEvalDimension, RunEvalRecommendation};
use serde_json::{Value, json};

/// Run 评估输入事实摘要（纯数据，无数据库依赖）。
#[derive(Debug, Clone)]
pub struct RunEvalInput {
    pub status: String,
    pub duration_ms: i64,
    pub total_nodes: i64,
    pub failed_nodes: i64,
    pub retry_attempts: i64,
    pub rework_count: i64,
    pub total_tokens: i64,
    pub cost_usd: f64,
    pub artifact_count: i64,
    pub approval_rejections: i64,
    pub has_mr_delivery: bool,
    pub has_preview: bool,
}

/// 计算结果输出（评分、评级、维度拆解、事实与建议）。
#[derive(Debug, Clone)]
pub struct ComputedRunEval {
    pub overall_score: f64,
    pub grade: String,
    pub dimensions: BTreeMap<String, RunEvalDimension>,
    pub deterministic_facts: Value,
    pub summary: String,
    pub recommendations: Vec<RunEvalRecommendation>,
}

/// 执行六维度确定性评估：控制流、时延、工具稳定性、Token 经济性、自愈恢复与交付完整度。
pub fn compute_run_evaluation(input: &RunEvalInput) -> ComputedRunEval {
    let mut dims = BTreeMap::new();

    // 1. 控制流（0.20）
    let mut control_score = 100.0_f64;
    let mut control_findings = Vec::new();
    if input.status == "cancelled" {
        control_score -= 35.0;
        control_findings.push("运行被提前取消，未完成全部 DAG 交付".to_string());
    } else if input.status == "failed" {
        control_score -= 40.0;
        control_findings.push("主流程未能抵达成功终态".to_string());
    }
    if input.rework_count > 0 {
        let penalty = (input.rework_count as f64 * 12.0).min(36.0);
        control_score -= penalty;
        control_findings.push(format!("触发 {} 次返工打回环", input.rework_count));
    }
    if input.approval_rejections > 0 {
        control_score -= (input.approval_rejections as f64 * 10.0).min(25.0);
        control_findings.push(format!("存在 {} 次人工审批驳回", input.approval_rejections));
    }
    control_score = control_score.clamp(0.0, 100.0);
    dims.insert(
        "control".to_string(),
        RunEvalDimension {
            key: "control".to_string(),
            label: "流程控制与收敛".to_string(),
            score: control_score,
            weight: 0.20,
            findings: control_findings,
        },
    );

    // 2. 时延（0.15）
    let secs = (input.duration_ms as f64 / 1000.0).max(0.0);
    let latency_score = if secs <= 30.0 {
        98.0
    } else if secs <= 180.0 {
        88.0
    } else if secs <= 600.0 {
        72.0
    } else {
        55.0
    };
    dims.insert(
        "latency".to_string(),
        RunEvalDimension {
            key: "latency".to_string(),
            label: "执行耗时表现".to_string(),
            score: latency_score,
            weight: 0.15,
            findings: vec![format!("总耗时 {:.1} 秒", secs)],
        },
    );

    // 3. 工具与节点稳定度（0.15）
    let tools_score = if input.total_nodes <= 0 {
        60.0
    } else {
        let err_ratio = (input.failed_nodes as f64) / (input.total_nodes as f64);
        (100.0 - err_ratio * 80.0).clamp(0.0, 100.0)
    };
    dims.insert(
        "tools".to_string(),
        RunEvalDimension {
            key: "tools".to_string(),
            label: "节点与工具稳定性".to_string(),
            score: tools_score,
            weight: 0.15,
            findings: vec![format!(
                "共 {} 个节点执行记录，其中失败 {} 次",
                input.total_nodes, input.failed_nodes
            )],
        },
    );

    // 4. Token 经济性（0.15）
    let tokens_score = if input.total_tokens <= 20_000 {
        96.0
    } else if input.total_tokens <= 120_000 {
        84.0
    } else if input.total_tokens <= 300_000 {
        68.0
    } else {
        52.0
    };
    dims.insert(
        "tokens".to_string(),
        RunEvalDimension {
            key: "tokens".to_string(),
            label: "Token 与成本效率".to_string(),
            score: tokens_score,
            weight: 0.15,
            findings: vec![format!(
                "累计消耗 {} Tokens (约 ${:.4})",
                input.total_tokens, input.cost_usd
            )],
        },
    );

    // 5. 自愈与重试（0.15）
    let recovery_score = if input.failed_nodes == 0 && input.retry_attempts == 0 {
        98.0
    } else if input.status == "succeeded" {
        (90.0 - input.retry_attempts as f64 * 8.0).clamp(50.0, 95.0)
    } else {
        45.0
    };
    dims.insert(
        "recovery".to_string(),
        RunEvalDimension {
            key: "recovery".to_string(),
            label: "故障自愈能力".to_string(),
            score: recovery_score,
            weight: 0.15,
            findings: vec![format!("自动重试次数: {}", input.retry_attempts)],
        },
    );

    // 6. 交付成果（0.20）
    let mut delivery_score: f64 = if input.status == "succeeded" {
        75.0
    } else {
        35.0
    };
    let mut delivery_findings = Vec::new();
    if input.artifact_count > 0 {
        delivery_score += 15.0;
        delivery_findings.push(format!("沉淀交付产物 {} 件", input.artifact_count));
    }
    if input.has_mr_delivery {
        delivery_score += 5.0;
        delivery_findings.push("已生成代码评审/MR 交付关联".to_string());
    }
    if input.has_preview {
        delivery_score += 5.0;
        delivery_findings.push("已发布静态预览站点".to_string());
    }
    delivery_score = delivery_score.clamp(0.0, 100.0);
    dims.insert(
        "delivery".to_string(),
        RunEvalDimension {
            key: "delivery".to_string(),
            label: "工程交付完整度".to_string(),
            score: delivery_score,
            weight: 0.20,
            findings: delivery_findings,
        },
    );

    let overall: f64 = dims.values().map(|d| d.score * d.weight).sum();
    let grade = match overall as u32 {
        90..=100 => "A",
        78..=89 => "B",
        60..=77 => "C",
        _ => "D",
    }
    .to_string();

    let mut recs = Vec::new();
    if input.rework_count > 0 || input.failed_nodes > 0 {
        recs.push(RunEvalRecommendation {
            id: "rec_strengthen_gate".to_string(),
            target_kind: "rule".to_string(),
            target_key: "verification_gate".to_string(),
            title: "加强前置验证门禁与自检命令".to_string(),
            rationale: format!(
                "本次运行出现 {} 次失败与 {} 次返工，建议在编码节点后增加确定性验证门禁以减少上游返工。",
                input.failed_nodes, input.rework_count
            ),
            patch_preview: "在节点 verification_gates 中启用严格单元测试与编译门禁。".to_string(),
            applied: false,
        });
    }
    if input.total_tokens > 120_000 {
        recs.push(RunEvalRecommendation {
            id: "rec_trim_prompt".to_string(),
            target_kind: "agent_role".to_string(),
            target_key: "prompt_budget".to_string(),
            title: "收敛上下文预算并拆分阶段角色".to_string(),
            rationale: format!(
                "单次消耗 {} Tokens 偏高，建议通过知识库按需检索替代整库注入。",
                input.total_tokens
            ),
            patch_preview: "配置角色 max_tokens 与按需知识库 MCP 工具检索。".to_string(),
            applied: false,
        });
    }

    let summary = format!(
        "综合质量评分 {:.1} 分（等级 {}）：{}个节点，耗时 {:.1}s，产出 {} 件产物。",
        overall, grade, input.total_nodes, secs, input.artifact_count
    );

    let facts = json!({
        "status": input.status,
        "duration_ms": input.duration_ms,
        "total_nodes": input.total_nodes,
        "failed_nodes": input.failed_nodes,
        "rework_count": input.rework_count,
        "total_tokens": input.total_tokens,
        "cost_usd": input.cost_usd,
        "artifact_count": input.artifact_count,
        "has_mr_delivery": input.has_mr_delivery,
        "has_preview": input.has_preview,
    });

    ComputedRunEval {
        overall_score: (overall * 10.0).round() / 10.0,
        grade,
        dimensions: dims,
        deterministic_facts: facts,
        summary,
        recommendations: recs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_quality_succeeded_run_scores_grade_a() {
        let out = compute_run_evaluation(&RunEvalInput {
            status: "succeeded".to_string(),
            duration_ms: 12_000,
            total_nodes: 3,
            failed_nodes: 0,
            retry_attempts: 0,
            rework_count: 0,
            total_tokens: 4_500,
            cost_usd: 0.01,
            artifact_count: 2,
            approval_rejections: 0,
            has_mr_delivery: true,
            has_preview: true,
        });
        assert_eq!(out.grade, "A");
        assert!(out.overall_score >= 90.0);
    }
}
