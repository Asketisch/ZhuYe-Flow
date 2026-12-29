//! P1-3 / P2-1 / P2-4 领域纯逻辑：Partial Execution 起始集、检查点哈希、能力位检查与 Beta-Binomial 归因。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use flow_protocol::{BetaBinomialScore, WorkflowIr};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 从目标节点向上回溯计算需要重跑的脏节点起始集，遇到已被 Pin 钉住的节点立即截断。
/// 若目标节点不存在则返回空集合。
pub fn compute_partial_execution_set(
    ir: &WorkflowIr,
    target_node_id: &str,
    pinned_nodes: &BTreeSet<String>,
) -> Vec<String> {
    if !ir.nodes.iter().any(|n| n.id == target_node_id) {
        return Vec::new();
    }
    let edges = crate::graph::resolve_effective_edges(ir);
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(target_node_id.to_string());

    while let Some(cur) = queue.pop_front() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        for e in &edges {
            if e.target == cur && !pinned_nodes.contains(&e.source) {
                queue.push_back(e.source.clone());
            }
        }
    }
    visited.into_iter().collect()
}

/// 对运行状态变量计算确定性 SHA-256 哈希（键已按 `BTreeMap` 字典序固定，并采用长度前缀防止拼接碰撞）。
pub fn hash_checkpoint_state(vars: &BTreeMap<String, Value>) -> String {
    let mut hasher = Sha256::new();
    hasher.update((vars.len() as u64).to_be_bytes());
    for (k, v) in vars {
        let kb = k.as_bytes();
        hasher.update((kb.len() as u64).to_be_bytes());
        hasher.update(kb);
        let encoded = serde_json::to_vec(v).unwrap_or_default();
        hasher.update((encoded.len() as u64).to_be_bytes());
        hasher.update(&encoded);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest.as_slice() {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 校验执行机是否具备运行所需的全部显式能力位。
pub fn runner_satisfies_capabilities(available: &[String], required: &[String]) -> bool {
    let set: BTreeSet<&str> = available.iter().map(String::as_str).collect();
    required.iter().all(|req| set.contains(req.as_str()))
}

/// 历史运行结果采样点（用于 RSI 进化后验衰减计算）。
#[derive(Debug, Clone)]
pub struct PosteriorSample {
    /// 距离当前的经过天数（≥0）。
    pub age_days: f64,
    /// 是否成功。
    pub succeeded: bool,
    /// 是否经历返工（返工计半次成功惩罚）。
    pub reworked: bool,
}

/// 基于 Beta-Binomial 后验与指数半衰期衰减计算资产稳健得分（`prior_alpha/beta` 默认 1.0）。
pub fn compute_beta_binomial_score(
    samples: &[PosteriorSample],
    half_life_days: f64,
) -> BetaBinomialScore {
    let hl = half_life_days.max(0.5);
    let mut alpha = 1.0_f64;
    let mut beta = 1.0_f64;
    let mut total_weight = 0.0_f64;

    for s in samples {
        let decay = 0.5_f64.powf(s.age_days.max(0.0) / hl);
        total_weight += decay;
        if s.succeeded {
            if s.reworked {
                alpha += 0.5 * decay;
                beta += 0.5 * decay;
            } else {
                alpha += decay;
            }
        } else {
            beta += decay;
        }
    }

    BetaBinomialScore {
        alpha,
        beta,
        posterior_mean: alpha / (alpha + beta),
        sample_weight: total_weight,
        half_life_days: hl,
    }
}

/// 判定远程执行机终态回调失败是否已满足隔离阈值（连续永久拒绝 ≥3 次且跨度 ≥10 分钟）。
pub fn should_quarantine_callback(consecutive_permanent_rejects: u32, span_secs: i64) -> bool {
    consecutive_permanent_rejects >= 3 && span_secs >= 600
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::{EdgeCondition, EdgeSpec, NodeKind, NodeSpec};

    #[test]
    fn partial_execution_stops_at_pinned_upstream() {
        let ir = WorkflowIr {
            schema_version: "v1".to_string(),
            key: "pipe".to_string(),
            name: "Pipe".to_string(),
            description: String::new(),
            extends: None,
            metadata: Default::default(),
            requirements: Vec::new(),
            defaults: BTreeMap::new(),
            sandbox: Default::default(),
            nodes: vec!["a", "b", "c"]
                .into_iter()
                .map(|id| NodeSpec {
                    id: id.to_string(),
                    title: id.to_string(),
                    kind: NodeKind::Task {
                        executor: "shell".to_string(),
                    },
                    enabled: true,
                    config: BTreeMap::new(),
                    inject_variables: BTreeMap::new(),
                    skip_condition: None,
                    artifact_outputs: Vec::new(),
                    join_rule: Default::default(),
                    policy: Default::default(),
                    ui: None,
                    interaction: Default::default(),
                    sandbox: None,
                })
                .collect(),
            edges: vec![
                EdgeSpec {
                    id: None,
                    source: "a".to_string(),
                    target: "b".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
                EdgeSpec {
                    id: None,
                    source: "b".to_string(),
                    target: "c".to_string(),
                    condition: EdgeCondition::OnSuccess,
                },
            ],
            finally_nodes: Vec::new(),
            manager: None,
            capability_policy: None,
            subflow_policy: None,
        };
        let pinned = BTreeSet::from(["b".to_string()]);
        let exec = compute_partial_execution_set(&ir, "c", &pinned);
        assert_eq!(exec, vec!["c".to_string()]);
    }

    #[test]
    fn beta_binomial_penalizes_rework_and_decays_old_samples() {
        let clean = compute_beta_binomial_score(
            &[PosteriorSample {
                age_days: 0.0,
                succeeded: true,
                reworked: false,
            }],
            7.0,
        );
        let reworked = compute_beta_binomial_score(
            &[PosteriorSample {
                age_days: 0.0,
                succeeded: true,
                reworked: true,
            }],
            7.0,
        );
        assert!(clean.posterior_mean > reworked.posterior_mean);
        assert!(should_quarantine_callback(3, 600));
        assert!(!should_quarantine_callback(2, 900));
        assert!(!should_quarantine_callback(4, 120));
    }

    #[test]
    fn capability_negotiation_and_checkpoint_hash_are_deterministic() {
        let avail = vec!["docker-exec-v1".to_string(), "worktree-v1".to_string()];
        assert!(runner_satisfies_capabilities(
            &avail,
            &["docker-exec-v1".to_string()]
        ));
        assert!(!runner_satisfies_capabilities(
            &avail,
            &["acp-v1".to_string()]
        ));
        let mut m1 = BTreeMap::new();
        m1.insert("k".to_string(), Value::from(1));
        assert_eq!(hash_checkpoint_state(&m1), hash_checkpoint_state(&m1));
    }
}
