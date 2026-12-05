#![deny(warnings)]
//! 轻量 5 段式 Cron 表达式求值器（分 时 日 月 周，UTC 基准）。

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};

fn match_field(expr: &str, value: u32, min: u32, max: u32) -> Result<bool, String> {
    for part in expr.split(',') {
        let p = part.trim();
        if p == "*" {
            return Ok(true);
        }
        if let Some(step_str) = p.strip_prefix("*/") {
            let step: u32 = step_str
                .parse()
                .map_err(|_| format!("非法步长表达式: {p}"))?;
            if step == 0 {
                return Err("Cron 步长不能为 0".to_string());
            }
            if (value - min).is_multiple_of(step) {
                return Ok(true);
            }
            continue;
        }
        if let Some((start_s, end_s)) = p.split_once('-') {
            let start: u32 = start_s.parse().map_err(|_| format!("非法区间: {p}"))?;
            let end: u32 = end_s.parse().map_err(|_| format!("非法区间: {p}"))?;
            if start <= value && value <= end && end <= max {
                return Ok(true);
            }
            continue;
        }
        let exact: u32 = p.parse().map_err(|_| format!("非法 Cron 数值: {p}"))?;
        if exact < min || exact > max {
            return Err(format!("Cron 数值越界 {exact} (允许 {min}..={max})"));
        }
        if exact == value {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 计算指定时刻之后最近一次符合 5 段 Cron 表达式的触发时间（向后最多检索 32 天）。
pub fn next_cron_occurrence(expr: &str, after: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(format!("Cron 表达式必须为 5 段，实际收到: `{expr}`"));
    }

    let base_secs = after.timestamp() - after.timestamp().rem_euclid(60) + 60;
    let mut cursor =
        DateTime::<Utc>::from_timestamp(base_secs, 0).ok_or_else(|| "时间戳溢出".to_string())?;

    for _ in 0..(32 * 24 * 60) {
        let minute_ok = match_field(parts[0], cursor.minute(), 0, 59)?;
        let hour_ok = match_field(parts[1], cursor.hour(), 0, 23)?;
        let day_ok = match_field(parts[2], cursor.day(), 1, 31)?;
        let month_ok = match_field(parts[3], cursor.month(), 1, 12)?;
        let weekday = cursor.weekday().num_days_from_sunday();
        let weekday_ok = match_field(parts[4], weekday, 0, 7)?;
        if minute_ok && hour_ok && day_ok && month_ok && weekday_ok {
            return Ok(cursor);
        }
        cursor += Duration::minutes(1);
    }

    Err(format!("在未来 32 天内未找到匹配的触发时刻: `{expr}`"))
}

/// 连续计算未来 `count` 次符合 5 段 Cron 表达式的触发时间列表。
pub fn next_cron_occurrences(
    expr: &str,
    after: DateTime<Utc>,
    count: usize,
) -> Result<Vec<DateTime<Utc>>, String> {
    let target = count.clamp(1, 20);
    let mut results = Vec::with_capacity(target);
    let mut cursor = after;
    for _ in 0..target {
        let next = next_cron_occurrence(expr, cursor)?;
        results.push(next);
        cursor = next;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn cron_matches_every_5_minutes_and_fixed_hour() {
        let base = Utc.with_ymd_and_hms(2026, 6, 1, 10, 2, 15).unwrap();
        let next = next_cron_occurrence("*/5 * * * *", base).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 6, 1, 10, 5, 0).unwrap());

        let daily = next_cron_occurrence("30 14 * * *", base).unwrap();
        assert_eq!(daily, Utc.with_ymd_and_hms(2026, 6, 1, 14, 30, 0).unwrap());
    }

    #[test]
    fn cron_computes_multiple_occurrences_and_rejects_invalid() {
        let base = Utc.with_ymd_and_hms(2026, 6, 1, 10, 0, 0).unwrap();
        let list = next_cron_occurrences("0 * * * *", base, 3).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0], Utc.with_ymd_and_hms(2026, 6, 1, 11, 0, 0).unwrap());
        assert_eq!(list[2], Utc.with_ymd_and_hms(2026, 6, 1, 13, 0, 0).unwrap());
        assert!(next_cron_occurrence("* * *", base).is_err());
    }
}
