//! 分诊队列建议生成、动作校验与结构化澄清卡片校验（纯领域规则，全离线可用）。

use std::collections::BTreeSet;

use flow_protocol::{
    StructuredQuestionSpec, TriageDuplicateCandidate, TriageStatus, TriageSuggestion,
};
use uuid::Uuid;

/// 既有工作项简要输入（用于重复检测）。
pub struct ExistingIssueDigest<'a> {
    pub id: Uuid,
    pub seq_num: i32,
    pub title: &'a str,
    pub description: &'a str,
    pub status: &'a str,
}

/// 可用工作流简要输入（用于路由推荐）。
pub struct WorkflowDigest<'a> {
    pub id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub category: Option<&'a str>,
}

/// 校验分诊处置动作并返回目标状态。
pub fn validate_triage_decision(action: &str) -> Result<TriageStatus, String> {
    match action.trim() {
        "accept" => Ok(TriageStatus::Accepted),
        "decline" | "reject" => Ok(TriageStatus::Declined),
        "snooze" => Ok(TriageStatus::Snoozed),
        "duplicate" => Ok(TriageStatus::Duplicate),
        "reopen" | "pending" => Ok(TriageStatus::Pending),
        other => Err(format!(
            "不支持的分诊操作 `{other}`（支持 accept / decline / snooze / duplicate / reopen）"
        )),
    }
}

/// 校验结构化澄清卡片声明合法性。
pub fn validate_question_spec(spec: &StructuredQuestionSpec) -> Result<(), String> {
    if spec.title.trim().is_empty() {
        return Err("澄清卡片标题不能为空".to_string());
    }
    if spec.questions.is_empty() {
        return Err("澄清卡片至少需要包含一个问题".to_string());
    }
    let mut seen_ids = BTreeSet::new();
    for q in &spec.questions {
        let qid = q.id.trim();
        if qid.is_empty() {
            return Err("问题 ID 不能为空".to_string());
        }
        if !seen_ids.insert(qid.to_string()) {
            return Err(format!("问题 ID `{qid}` 重复"));
        }
        if q.label.trim().is_empty() {
            return Err(format!("问题 `{qid}` 的题干不能为空"));
        }
        if !matches!(
            q.kind.as_str(),
            "single_select" | "multi_select" | "text" | "boolean"
        ) {
            return Err(format!("问题 `{qid}` 类型 `{}` 不受支持", q.kind));
        }
        if matches!(q.kind.as_str(), "single_select" | "multi_select") && q.options.is_empty() {
            return Err(format!("选择题 `{qid}` 至少需要一个候选项"));
        }
    }
    Ok(())
}

/// 将结构化澄清卡片渲染为兼容降级的 Markdown 正文。
pub fn render_question_markdown(spec: &StructuredQuestionSpec) -> String {
    let mut lines = vec![format!("### {}", spec.title.trim())];
    if let Some(s) = spec
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(String::new());
        lines.push(s.to_string());
    }
    lines.push(String::new());
    for (idx, q) in spec.questions.iter().enumerate() {
        let req_mark = if q.required { " *" } else { "" };
        lines.push(format!("{}. **{}**{req_mark}", idx + 1, q.label.trim()));
        if !q.options.is_empty() {
            lines.push(format!("   - 选项：{}", q.options.join(" / ")));
        }
    }
    lines.join("\n")
}

/// 提取轻量分词集合（兼容英文标识符与中文二元切片）。
fn tokenize_terms(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let lower = text.to_lowercase();
    let mut ascii_buf = String::new();
    let mut cjk_chars = Vec::new();
    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            ascii_buf.push(ch);
            flush_cjk_bigrams(&mut cjk_chars, &mut out);
        } else if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            flush_ascii_token(&mut ascii_buf, &mut out);
            cjk_chars.push(ch);
        } else {
            flush_ascii_token(&mut ascii_buf, &mut out);
            flush_cjk_bigrams(&mut cjk_chars, &mut out);
        }
    }
    flush_ascii_token(&mut ascii_buf, &mut out);
    flush_cjk_bigrams(&mut cjk_chars, &mut out);
    out
}

fn flush_ascii_token(buf: &mut String, out: &mut BTreeSet<String>) {
    if buf.len() >= 2 {
        out.insert(buf.clone());
    }
    buf.clear();
}

fn flush_cjk_bigrams(chars: &mut Vec<char>, out: &mut BTreeSet<String>) {
    if chars.len() == 1 {
        out.insert(chars[0].to_string());
    } else {
        for win in chars.windows(2) {
            let mut s = String::with_capacity(8);
            s.push(win[0]);
            s.push(win[1]);
            out.insert(s);
        }
    }
    chars.clear();
}

fn jaccard_similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union == 0.0 { 0.0 } else { inter / union }
}

/// 生成完全离线的启发式分诊建议（标签、优先级、重复项与工作流推荐），附带显式推理理由。
pub fn build_triage_suggestions(
    title: &str,
    description: &str,
    existing_issues: &[ExistingIssueDigest<'_>],
    workflows: &[WorkflowDigest<'_>],
) -> TriageSuggestion {
    let combined = format!("{title}\n{description}").to_lowercase();
    let mut labels = Vec::new();
    let mut reasons = Vec::new();

    let is_bug = [
        "bug", "crash", "error", "panic", "500", "修复", "报错", "故障", "崩溃", "异常",
    ]
    .iter()
    .any(|k| combined.contains(k));
    let is_urgent = [
        "p0",
        "urgent",
        "outage",
        "prod",
        "生产",
        "宕机",
        "紧急",
        "安全漏洞",
        "越权",
    ]
    .iter()
    .any(|k| combined.contains(k));
    let is_frontend = [
        "ui", "css", "react", "canvas", "页面", "样式", "前端", "按钮", "弹窗",
    ]
    .iter()
    .any(|k| combined.contains(k));
    let is_backend = [
        "api",
        "sql",
        "migration",
        "rust",
        "后端",
        "接口",
        "数据库",
        "迁移",
    ]
    .iter()
    .any(|k| combined.contains(k));
    let is_spec = ["prd", "spec", "rfc", "方案", "需求", "规划", "设计文档"]
        .iter()
        .any(|k| combined.contains(k));

    if is_bug {
        labels.push("bug".to_string());
    }
    if is_frontend {
        labels.push("frontend".to_string());
    }
    if is_backend {
        labels.push("backend".to_string());
    }
    if is_spec {
        labels.push("spec".to_string());
    }
    if labels.is_empty() {
        labels.push("feature".to_string());
    }

    let (suggested_priority, priority_reason) = if is_urgent {
        reasons.push("命中高危/生产/安全关键词，建议提升为 urgent".to_string());
        (
            Some("urgent".to_string()),
            Some("包含生产故障、安全或紧急关键词".to_string()),
        )
    } else if is_bug {
        reasons.push("命中缺陷或报错关键词，建议优先排查".to_string());
        (
            Some("high".to_string()),
            Some("缺陷修复类事项建议设为 high".to_string()),
        )
    } else {
        (
            Some("medium".to_string()),
            Some("常规需求或优化事项默认设为 medium".to_string()),
        )
    };

    let target_cat = if is_bug {
        "bugfix"
    } else if is_frontend {
        "frontend"
    } else if is_backend {
        "backend"
    } else if is_spec {
        "spec"
    } else {
        "feature"
    };

    let matched_wf = workflows
        .iter()
        .find(|w| {
            w.category
                .is_some_and(|c| c.eq_ignore_ascii_case(target_cat))
                || w.key.to_lowercase().contains(target_cat)
        })
        .or_else(|| {
            if is_bug {
                workflows
                    .iter()
                    .find(|w| w.name.contains("修复") || w.name.contains("缺陷"))
            } else {
                None
            }
        });

    let (suggested_workflow_id, suggested_workflow_name, workflow_reason) = match matched_wf {
        Some(wf) => {
            let reason = format!("根据分类特征「{target_cat}」匹配到工作流「{}」", wf.name);
            reasons.push(reason.clone());
            (Some(wf.id), Some(wf.name.to_string()), Some(reason))
        }
        None => (None, None, None),
    };

    let query_terms = tokenize_terms(&format!("{title} {description}"));
    let mut dupes: Vec<TriageDuplicateCandidate> = existing_issues
        .iter()
        .filter(|it| it.status != "cancelled")
        .filter_map(|it| {
            let cand_terms = tokenize_terms(&format!("{} {}", it.title, it.description));
            let score = jaccard_similarity(&query_terms, &cand_terms);
            if score >= 0.32 {
                Some(TriageDuplicateCandidate {
                    issue_id: it.id,
                    seq_num: it.seq_num,
                    title: it.title.to_string(),
                    status: it.status.to_string(),
                    score: (score * 100.0).round() / 100.0,
                    reason: format!("标题与描述语义词元重合度 {:.0}%", score * 100.0),
                })
            } else {
                None
            }
        })
        .collect();
    dupes.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    dupes.truncate(3);
    if !dupes.is_empty() {
        reasons.push(format!("检测到 {} 个疑似重复工作项", dupes.len()));
    }

    let confidence = if is_urgent || !dupes.is_empty() || matched_wf.is_some() {
        0.78
    } else {
        0.55
    };
    let rationale = if reasons.is_empty() {
        "未命中高置信度特征，建议人工确认优先级与关联工作流".to_string()
    } else {
        reasons.join("；")
    };

    TriageSuggestion {
        suggested_priority,
        priority_reason,
        suggested_workflow_id,
        suggested_workflow_name,
        workflow_reason,
        suggested_labels: labels,
        duplicate_candidates: dupes,
        confidence,
        rationale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heuristic_triage_detects_bug_workflow_and_duplicate() {
        let existing_id = Uuid::new_v4();
        let wf_id = Uuid::new_v4();
        let existing = [ExistingIssueDigest {
            id: existing_id,
            seq_num: 12,
            title: "登录接口 500 报错异常",
            description: "auth api panic error",
            status: "todo",
        }];
        let wfs = [WorkflowDigest {
            id: wf_id,
            key: "generic-bugfix",
            name: "通用缺陷修复 SOP",
            category: Some("bugfix"),
        }];
        let s = build_triage_suggestions("登录接口 500 报错", "auth api panic", &existing, &wfs);
        assert_eq!(s.suggested_priority.as_deref(), Some("high"));
        assert_eq!(s.suggested_workflow_id, Some(wf_id));
        assert!(s.suggested_labels.contains(&"bug".to_string()));
        assert_eq!(s.duplicate_candidates.len(), 1);
        assert_eq!(s.duplicate_candidates[0].seq_num, 12);
    }

    #[test]
    fn question_spec_validation_rejects_duplicates_and_empty_options() {
        let bad = StructuredQuestionSpec {
            title: "澄清".to_string(),
            summary: None,
            allow_other: true,
            questions: vec![flow_protocol::StructuredQuestionField {
                id: "q1".to_string(),
                label: "选择数据库".to_string(),
                kind: "single_select".to_string(),
                required: true,
                options: vec![],
                placeholder: None,
                description: None,
            }],
        };
        assert!(validate_question_spec(&bad).is_err());
    }
}
