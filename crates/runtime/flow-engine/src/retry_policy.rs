//! 节点重试策略、错误分类、指数退避抖动与 `Retry-After` 解析（参考 Temporal 与 LangGraph）。

use std::time::Duration;

use flow_protocol::NodeExecutionPolicy;

/// 判定节点错误是否允许继续重试（命中 `non_retryable_errors` 或内置确定性错误特征则立即中止）。
pub fn is_retryable_node_error(err: &str, policy: &NodeExecutionPolicy) -> bool {
    let lower = err.to_ascii_lowercase();
    for needle in &policy.non_retryable_errors {
        let n = needle.trim();
        if !n.is_empty() && lower.contains(&n.to_ascii_lowercase()) {
            return false;
        }
    }
    const BUILTIN_NON_RETRYABLE: &[&str] = &[
        "模板渲染失败",
        "undefined variable",
        "未定义变量",
        "路径穿越",
        "permission denied",
        "access denied",
        "http 400",
        "http 401",
        "http 402",
        "http 403",
        "http 404",
        "http 413",
        "http 422",
        "status 400",
        "status 401",
        "status 402",
        "status 403",
        "status 404",
        "status 413",
        "status 422",
        // 修复 GAP-1：匹配 zhuye-agent LlmError::Display 与 TurnAborted 错误码，避免不可重试 LLM 故障空转重试。
        "auth failed",
        "[auth_failed]",
        "invalid request:",
        "[invalid_request]",
        "context length exceeded",
        "[context_too_long]",
        "prompt is too long",
        "provider error: 400",
        "provider error: 401",
        "provider error: 402",
        "provider error: 403",
        "provider error: 404",
        "provider error: 413",
        "provider error: 422",
        "insufficient_quota",
        "insufficient balance",
        "resource_exhausted",
        "usage_limit_reached",
        "=auth",
        "quota_exhausted",
        "=context_too_long",
        "=invalid_request",
    ];
    !BUILTIN_NON_RETRYABLE.iter().any(|p| lower.contains(p))
}

/// 若错误信息包含 `retry-after: <secs>` 或 `retry after <ms>ms` 提示，提取单次覆盖退避毫秒数（封顶 300s）。
pub fn parse_retry_after_ms(err: &str) -> Option<u64> {
    let lower = err.to_ascii_lowercase();
    if let Some(idx) = lower.find("retry-after") {
        let rest = lower[idx + "retry-after".len()..].trim_start_matches([':', ' ', '=']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits
                .parse::<u64>()
                .ok()
                .map(|s| s.min(300).saturating_mul(1000));
        }
    }
    if let Some(idx) = lower.find("retry after") {
        let rest = lower[idx + "retry after".len()..].trim_start_matches([':', ' ', '=']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let suffix = rest[digits.len()..].trim_start();
            let val = digits.parse::<u64>().ok()?;
            return Some(if suffix.starts_with("ms") {
                val.min(300_000)
            } else {
                val.min(300).saturating_mul(1000)
            });
        }
    }
    None
}

/// 计算指数退避 + `0.8x + 0.2x*rand` 抖动毫秒数（全整数饱和防浮点转整溢出睡 292 年）。
pub fn compute_retry_backoff_ms(
    retry_idx: u32,
    policy: &NodeExecutionPolicy,
    err: &str,
    seed: u64,
) -> u64 {
    if let Some(override_ms) = parse_retry_after_ms(err) {
        return override_ms.max(10);
    }
    let init_secs = policy.retry_initial_secs.unwrap_or(0.5);
    let init_ms = if init_secs.is_finite() && init_secs > 0.0 {
        (init_secs * 1000.0).clamp(10.0, 300_000.0) as u64
    } else {
        500
    };
    let max_secs = policy.retry_max_secs.unwrap_or(30.0);
    let max_ms = if max_secs.is_finite() && max_secs > 0.0 {
        ((max_secs * 1000.0).clamp(init_ms as f64, 600_000.0)) as u64
    } else {
        30_000.max(init_ms)
    };
    let coeff = policy.backoff_coeff.unwrap_or(2.0);
    let coeff = if coeff.is_finite() && coeff >= 1.0 {
        coeff.min(10.0)
    } else {
        2.0
    };
    // 在 f64 域计算后先与 max_ms 比较再转型，规避 amd64/arm64 溢出回绕与饱和陷阱。
    let raw = (init_ms as f64) * coeff.powi(retry_idx.min(16) as i32);
    let base = if raw.is_finite() && raw < (max_ms as f64) {
        raw as u64
    } else {
        max_ms
    };
    let jitter_pct = seed % 201; // 0..=200 => 0%..=20%
    (base / 10)
        .saturating_mul(8)
        .saturating_add((base / 1000).saturating_mul(jitter_pct))
        .min(max_ms)
        .max(10)
}

/// 构造兜底 `start_to_close` 超时时间（默认 3600s，防缺失内部超时的执行器永久挂死）。
pub fn resolve_engine_timeout(policy: &NodeExecutionPolicy) -> Duration {
    Duration::from_secs(policy.timeout_secs.unwrap_or(3600).max(1))
}

/// 节点重试循环执行结果。
pub enum RetryExecResult {
    Succeeded(Box<flow_nodes::NodeOutput>, flow_protocol::TokenUsage),
    Cancelled(flow_protocol::TokenUsage, String),
    Exhausted(Option<String>, flow_protocol::TokenUsage),
}

/// 驱动单节点执行器重试、总超时、静默硬超时与可取消指数退避。
#[allow(clippy::too_many_arguments)]
pub async fn execute_with_retry_and_timeout(
    engine: &crate::WorkflowEngine,
    run: &flow_storage::RunRow,
    snapshot: &flow_protocol::WorkflowSnapshot,
    node: &flow_protocol::NodeSpec,
    executor: &dyn flow_nodes::NodeExecutor,
    attempt: i32,
    effective_config: &serde_json::Value,
    prompt_vars: &std::collections::BTreeMap<String, serde_json::Value>,
    effective_env: &std::collections::BTreeMap<String, String>,
    workspace_dir: &std::path::Path,
    effective_sandbox: &flow_nodes::ActiveSandbox,
    cancel: &tokio_util::sync::CancellationToken,
) -> RetryExecResult {
    let max_attempts = node.policy.max_retries.saturating_add(1);
    let mut last_err = None;
    let mut total_usage = flow_protocol::TokenUsage::default();
    for retry_idx in 0..max_attempts {
        if cancel.is_cancelled() {
            return RetryExecResult::Cancelled(total_usage, "节点执行被取消".to_string());
        }
        let idle_cancel = cancel.child_token();
        let (tx, rx) = tokio::sync::mpsc::channel::<flow_protocol::FlowEvent>(256);
        let fwd_handle = crate::phase_watchdog::spawn_batched_event_forwarder_with_idle(
            engine.storage().clone(),
            run.id,
            node.id.clone(),
            attempt,
            effective_sandbox.sandbox_id,
            effective_sandbox.container_name.clone(),
            rx,
            node.policy.idle_timeout_secs,
            Some(idle_cancel.clone()),
        );
        let scratch_dir = workspace_dir
            .join(".zhuye_flow_scratch")
            .join(format!("{}_a{attempt}_r{retry_idx}", node.id));
        let ctx = flow_nodes::NodeRunContext {
            run_id: run.id,
            attempt,
            rendered_config: effective_config.clone(),
            workflow_vars: prompt_vars.clone(),
            env: effective_env.clone(),
            snapshot: snapshot.clone(),
            workspace_dir: workspace_dir.to_path_buf(),
            scratch_dir,
            artifact_root_dir: engine
                .storage()
                .blob_store()
                .local_root_dir()
                .map(std::path::Path::to_path_buf),
            sandbox: effective_sandbox.clone(),
            harnesses: engine.config().harnesses.clone(),
            event_tx: tx,
            cancel: idle_cancel.clone(),
        };
        let exec_timeout = resolve_engine_timeout(&node.policy);
        let res = match tokio::time::timeout(exec_timeout, executor.execute(node, ctx)).await {
            Ok(inner) => inner,
            Err(_) => Err(flow_nodes::NodeError::Execution(format!(
                "节点执行超时 (start_to_close={}s)",
                exec_timeout.as_secs()
            ))),
        };
        let _ = fwd_handle.await;
        match res {
            Ok(out) => {
                total_usage.add_assign(&out.usage);
                return RetryExecResult::Succeeded(Box::new(out), total_usage);
            }
            Err(flow_nodes::NodeError::Cancelled) if cancel.is_cancelled() => {
                return RetryExecResult::Cancelled(total_usage, "节点执行被取消".to_string());
            }
            Err(err) => {
                let msg = if matches!(err, flow_nodes::NodeError::Cancelled)
                    && idle_cancel.is_cancelled()
                {
                    format!(
                        "节点静默超时 (idle_timeout={}s)",
                        node.policy.idle_timeout_secs.unwrap_or(0)
                    )
                } else {
                    err.to_string()
                };
                let retryable = is_retryable_node_error(&msg, &node.policy);
                last_err = Some(msg.clone());
                if retryable && retry_idx + 1 < max_attempts {
                    let delay_ms = compute_retry_backoff_ms(
                        retry_idx,
                        &node.policy,
                        &msg,
                        (attempt.max(0) as u64).wrapping_add(u64::from(retry_idx)),
                    );
                    crate::state::emit_flow_event(
                        engine.storage(),
                        run.id,
                        Some(&node.id),
                        flow_protocol::FlowEventCategory::Lifecycle,
                        "node.retrying",
                        serde_json::json!({ "retry": retry_idx + 1, "max_retries": node.policy.max_retries, "delay_ms": delay_ms, "error": last_err }),
                    )
                    .await;
                    tokio::select! {
                        _ = cancel.cancelled() => {
                            return RetryExecResult::Cancelled(total_usage, "重试等待期间被取消".to_string());
                        }
                        _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                    }
                } else {
                    break;
                }
            }
        }
    }
    RetryExecResult::Exhausted(last_err, total_usage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_retryable_errors_stop_immediately_and_backoff_saturates() {
        let mut policy = NodeExecutionPolicy {
            retry_initial_secs: Some(1.0),
            retry_max_secs: Some(8.0),
            backoff_coeff: Some(2.0),
            non_retryable_errors: vec!["invalid schema".into()],
            ..Default::default()
        };
        assert!(!is_retryable_node_error("HTTP 400 Bad Request", &policy));
        assert!(!is_retryable_node_error("模板渲染失败: 缺少变量", &policy));
        assert!(!is_retryable_node_error("Invalid Schema error", &policy));
        assert!(!is_retryable_node_error(
            "Turn 中止 [AUTH_FAILED]: auth failed",
            &policy
        ));
        assert!(!is_retryable_node_error(
            "Turn 中止 [PROVIDER_ERROR]: provider error: 403 forbidden",
            &policy
        ));
        assert!(!is_retryable_node_error(
            "Turn 中止 [CONTEXT_TOO_LONG]: context length exceeded",
            &policy
        ));
        assert!(!is_retryable_node_error("insufficient_quota", &policy));
        assert!(is_retryable_node_error("HTTP 502 Bad Gateway", &policy));
        assert!(is_retryable_node_error(
            "Turn 中止 [RATE_LIMITED]: rate limited, retry after 1500ms",
            &policy
        ));
        assert!(is_retryable_node_error(
            "Turn 中止 [PROVIDER_ERROR]: provider error: 408 timeout",
            &policy
        ));

        let b0 = compute_retry_backoff_ms(0, &policy, "502", 100);
        assert!((800..=1000).contains(&b0), "b0={b0}");
        let b_big = compute_retry_backoff_ms(99, &policy, "502", 200);
        assert_eq!(b_big, 8000, "超大重试次数必须精确封顶 max_ms");

        policy.backoff_coeff = Some(f64::INFINITY);
        let b_inf = compute_retry_backoff_ms(5, &policy, "Retry-After: 3", 0);
        assert_eq!(b_inf, 3000, "Retry-After 应单次覆写退避");
        assert_eq!(
            parse_retry_after_ms("rate limited, retry after 1500ms"),
            Some(1500),
            "应解析 ZhuYe LlmError 毫秒格式 Retry-After"
        );
    }
}
