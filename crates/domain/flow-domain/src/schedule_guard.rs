//! 定时任务运行守卫：零 Token 前置检测脚本校验、临时截止时间策略与错误分级退避熔断。
//!
//! 本模块仅包含无 IO 纯规则逻辑，供控制面与执行面共享。

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

/// 前置检测脚本输出字节上限（64 KiB），防止失控输出打爆内存或日志。
pub const MAX_CHECK_SCRIPT_OUTPUT_BYTES: usize = 64 * 1024;

/// 前置检测脚本单次执行超时上限（秒）。
pub const CHECK_SCRIPT_TIMEOUT_SECS: u64 = 60;

/// 连续失败类别（不同根因适用不同退避阶梯与自动暂停阈值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleFailureKind {
    /// 认证失败、额度耗尽、计费阻断或目标模型不可用。
    AuthOrQuota,
    /// Agent/工作流执行完成但业务层显式上报失败。
    AgentReported,
    /// 网络抖动、上游 5xx 或临时限流。
    Transient,
    /// 其它未分类错误。
    Other,
}

impl ScheduleFailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthOrQuota => "auth_or_quota",
            Self::AgentReported => "agent_reported",
            Self::Transient => "transient",
            Self::Other => "other",
        }
    }

    /// 根据错误文本归类失败根因（不依赖外部状态）。
    pub fn classify(err: &str) -> Self {
        let lower = err.to_ascii_lowercase();
        if lower.contains("401")
            || lower.contains("403")
            || lower.contains("unauthorized")
            || lower.contains("authentication")
            || lower.contains("api key")
            || lower.contains("quota")
            || lower.contains("insufficient_quota")
            || lower.contains("billing")
            || lower.contains("credits")
            || lower.contains("model_not_found")
            || lower.contains("model not found")
            || lower.contains("未就绪")
            || lower.contains("凭据")
            || lower.contains("鉴权")
        {
            return Self::AuthOrQuota;
        }
        if lower.contains("429")
            || lower.contains("rate limit")
            || lower.contains("rate_limit")
            || lower.contains("timeout")
            || lower.contains("timed out")
            || lower.contains("超时")
            || lower.contains("connection")
            || lower.contains("network")
            || lower.contains("502")
            || lower.contains("503")
            || lower.contains("504")
            || lower.contains("unavailable")
        {
            return Self::Transient;
        }
        if lower.contains("agent_reported")
            || lower.contains("gate fail")
            || lower.contains("业务失败")
            || lower.contains("校验失败")
        {
            return Self::AgentReported;
        }
        Self::Other
    }

    /// 连续失败达到该次数并跨越对应时长窗口时自动暂停定时任务。
    pub fn auto_pause_policy(self) -> (i32, Duration) {
        match self {
            Self::AuthOrQuota => (3, Duration::days(1)),
            Self::Other => (5, Duration::days(3)),
            Self::AgentReported => (7, Duration::days(7)),
            Self::Transient => (10, Duration::days(14)),
        }
    }

    /// 第 `streak` 次连续失败后的退避时长（前两次立即按原计划尝试，第 3 次起拉长跳过间隔）。
    pub fn backoff_delay(self, streak: i32) -> Option<Duration> {
        if streak < 3 {
            return None;
        }
        let step = (streak - 3).max(0) as usize;
        let minutes: &[i64] = match self {
            Self::AuthOrQuota | Self::Other => &[30, 60, 120, 240, 480, 720],
            Self::AgentReported | Self::Transient => &[15, 30, 60],
        };
        let picked = minutes.get(step).copied().unwrap_or(*minutes.last()?);
        Some(Duration::minutes(picked))
    }
}

/// 一次失败结算后的定时任务守卫状态变更。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureStreakOutcome {
    pub next_streak: i32,
    pub failure_kind: ScheduleFailureKind,
    pub backoff_until: Option<DateTime<Utc>>,
    pub should_pause: bool,
    pub paused_reason: Option<String>,
}

/// 基于上次连击状态计算本次定时执行失败后的退避与自动暂停结果。
///
/// `first_failure_at` 若为空则视为本轮连击从 `scheduled_at` 开始计窗。
pub fn compute_failure_streak_outcome(
    prev_streak: i32,
    failure_kind: ScheduleFailureKind,
    scheduled_at: DateTime<Utc>,
    first_failure_at: Option<DateTime<Utc>>,
) -> FailureStreakOutcome {
    let next_streak = prev_streak.max(0).saturating_add(1);
    let backoff_until = failure_kind
        .backoff_delay(next_streak)
        .map(|d| scheduled_at + d);
    let (pause_threshold, pause_window) = failure_kind.auto_pause_policy();
    // 若已达次数阈值且故障持续跨度超过窗口，则自动暂停等待人工/凭证修复介入。
    // 防御原因：无此窗口限制会在高频 Cron 上数分钟内误停本可自愈的抖动任务。
    let elapsed_ok = first_failure_at.is_none_or(|t| scheduled_at - t >= pause_window)
        || next_streak >= pause_threshold.saturating_mul(2);
    let should_pause = next_streak >= pause_threshold && elapsed_ok;
    let paused_reason = if should_pause {
        Some(format!(
            "连续失败 {next_streak} 次（类别：{}），已自动暂停定时任务",
            failure_kind.as_str()
        ))
    } else {
        None
    };
    FailureStreakOutcome {
        next_streak,
        failure_kind,
        backoff_until,
        should_pause,
        paused_reason,
    }
}

/// 校验前置检测脚本名：必须为白名单脚本目录内的纯文件名，严禁路径分隔符、父目录引用或命令参数。
pub fn validate_check_script_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("check_script 不能为空".to_string());
    }
    if name.len() > 128 {
        return Err("check_script 文件名过长（上限 128 字符）".to_string());
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.starts_with('.') {
        return Err("check_script 必须是纯文件名，禁止包含路径分隔符或隐藏前缀".to_string());
    }
    if name.chars().any(char::is_whitespace) {
        return Err("check_script 禁止包含空白或命令行参数".to_string());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err("check_script 仅允许 ASCII 字母、数字、下划线、连字符与点号".to_string());
    }
    Ok(name.to_string())
}

/// 解析前置检测脚本标准输出：仅当最后一行非空文本精确为 `{"wakeAgent": false}` 时跳过本次模型唤醒。
///
/// 防御原因：任何意外格式、混杂报错或空输出都回退为“继续唤醒”，避免静默漏掉真实告警。
pub fn should_skip_wake_from_output(stdout: &str) -> bool {
    let Some(last_line) = stdout.lines().rev().map(str::trim).find(|l| !l.is_empty()) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(last_line) else {
        return false;
    };
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.len() == 1 && obj.get("wakeAgent").and_then(serde_json::Value::as_bool) == Some(false)
}

/// 判断调用方是否有权变更 `ends_at` 或恢复已结束任务（仅人类操作允许，自动化工具禁止擅自延期）。
pub fn validate_ends_at_update(
    is_human_actor: bool,
    already_ended: bool,
    current_ends_at: Option<DateTime<Utc>>,
    requested_ends_at: Option<DateTime<Utc>>,
    resume_requested: bool,
) -> Result<(), String> {
    if is_human_actor {
        if resume_requested
            && let Some(end) = requested_ends_at.or(current_ends_at)
            && end <= Utc::now()
        {
            return Err("截止时间已过，恢复任务前请先清除或延后 ends_at".to_string());
        }
        return Ok(());
    }
    if already_ended && resume_requested {
        return Err("已结束的临时定时任务仅允许人工恢复".to_string());
    }
    if let (Some(cur), Some(next)) = (current_ends_at, requested_ends_at)
        && next > cur
    {
        return Err("自动化调用禁止延后临时定时任务的 ends_at".to_string());
    }
    if current_ends_at.is_some() && requested_ends_at.is_none() {
        return Err("自动化调用禁止移除临时定时任务的 ends_at".to_string());
    }
    Ok(())
}

/// 将 `ends_at` 判定为是否已到期需要执行截止收口。
pub fn is_schedule_cutoff_due(
    ends_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    ended_at.is_none() && ends_at.is_some_and(|t| t <= now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn classifies_errors_and_applies_tiered_backoff() {
        assert_eq!(
            ScheduleFailureKind::classify("HTTP 401 unauthorized api key"),
            ScheduleFailureKind::AuthOrQuota
        );
        assert_eq!(
            ScheduleFailureKind::classify("upstream 503 timeout"),
            ScheduleFailureKind::Transient
        );
        assert_eq!(
            ScheduleFailureKind::classify("gate fail: missing coverage"),
            ScheduleFailureKind::AgentReported
        );
        assert_eq!(
            ScheduleFailureKind::classify("unexpected panic"),
            ScheduleFailureKind::Other
        );

        let t0 = Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap();
        let out2 =
            compute_failure_streak_outcome(1, ScheduleFailureKind::AuthOrQuota, t0, Some(t0));
        assert_eq!(out2.next_streak, 2);
        assert!(out2.backoff_until.is_none());
        assert!(!out2.should_pause);

        let out3_early = compute_failure_streak_outcome(
            2,
            ScheduleFailureKind::AuthOrQuota,
            t0 + Duration::hours(1),
            Some(t0),
        );
        assert_eq!(
            out3_early.backoff_until,
            Some(t0 + Duration::hours(1) + Duration::minutes(30))
        );
        assert!(!out3_early.should_pause);

        let out3_window = compute_failure_streak_outcome(
            2,
            ScheduleFailureKind::AuthOrQuota,
            t0 + Duration::hours(25),
            Some(t0),
        );
        assert!(out3_window.should_pause);
        assert!(out3_window.paused_reason.is_some());
    }

    #[test]
    fn validates_check_script_and_wake_output() {
        assert_eq!(
            validate_check_script_name("check_inbox.py").unwrap(),
            "check_inbox.py"
        );
        assert!(validate_check_script_name("../evil.sh").is_err());
        assert!(validate_check_script_name("dir/check.sh").is_err());
        assert!(validate_check_script_name("check.sh --flag").is_err());
        assert!(validate_check_script_name(".hidden").is_err());

        assert!(should_skip_wake_from_output(
            "checking...\n{\"wakeAgent\": false}\n"
        ));
        assert!(!should_skip_wake_from_output("{\"wakeAgent\": true}"));
        assert!(!should_skip_wake_from_output(
            "{\"wakeAgent\": false, \"extra\": 1}"
        ));
        assert!(!should_skip_wake_from_output("plain text"));
        assert!(!should_skip_wake_from_output(""));
    }

    #[test]
    fn protects_ends_at_against_non_human_extension() {
        let now = Utc::now();
        let cur = now + Duration::hours(2);
        let later = now + Duration::hours(10);
        assert!(validate_ends_at_update(false, false, Some(cur), Some(later), false).is_err());
        assert!(validate_ends_at_update(false, false, Some(cur), None, false).is_err());
        assert!(validate_ends_at_update(false, true, Some(cur), Some(cur), true).is_err());
        assert!(validate_ends_at_update(true, false, Some(cur), Some(later), false).is_ok());
        assert!(
            validate_ends_at_update(true, true, Some(now - Duration::hours(1)), None, true)
                .is_err()
        );
    }
}
