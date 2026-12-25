#![deny(warnings)]
//! 轻量 5 段式 Cron 表达式求值器（分 时 日 月 周，UTC 基准）。

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc};

/// 预解析后的单段 Cron 掩码（最大取值 59，直接用 `u64` 位图存储）。
struct CronField {
    mask: u64,
    wildcard: bool,
}

impl CronField {
    fn contains(&self, value: u32) -> bool {
        value < 64 && (self.mask & (1u64 << value)) != 0
    }
}

fn parse_field(expr: &str, min: u32, max: u32, is_weekday: bool) -> Result<CronField, String> {
    if expr.trim().is_empty() {
        return Err("Cron 字段不能为空".to_string());
    }
    let mut mask = 0u64;
    let mut wildcard = true;

    // 校验逗号分隔的所有子项（不得提前短路返回，以免漏掉后续非法语法）。
    for raw_part in expr.split(',') {
        let p = raw_part.trim();
        if p.is_empty() {
            return Err(format!("Cron 字段包含空项: `{expr}`"));
        }
        let (range_part, step) = if let Some((lhs, step_str)) = p.split_once('/') {
            let step: u32 = step_str
                .parse()
                .map_err(|_| format!("非法步长表达式: {p}"))?;
            if step == 0 {
                return Err("Cron 步长不能为 0".to_string());
            }
            (lhs.trim(), step)
        } else {
            (p, 1u32)
        };

        let (start, end) = if range_part == "*" {
            if step > 1 {
                wildcard = false;
            }
            (min, if is_weekday { 6 } else { max })
        } else if let Some((start_s, end_s)) = range_part.split_once('-') {
            wildcard = false;
            let start: u32 = start_s.parse().map_err(|_| format!("非法区间: {p}"))?;
            let end: u32 = end_s.parse().map_err(|_| format!("非法区间: {p}"))?;
            if start < min || end > max || start > end {
                return Err(format!("Cron 区间越界或倒置 `{p}` (允许 {min}..={max})"));
            }
            (start, end)
        } else {
            wildcard = false;
            let exact: u32 = range_part
                .parse()
                .map_err(|_| format!("非法 Cron 数值: {p}"))?;
            if exact < min || exact > max {
                return Err(format!("Cron 数值越界 {exact} (允许 {min}..={max})"));
            }
            if step > 1 {
                // 形如 `5/15` 表示从 5 起每 15 步直到上限。
                (exact, if is_weekday { 6 } else { max })
            } else {
                (exact, exact)
            }
        };

        let mut v = start;
        while v <= end {
            // 周日 `7` 统一归一化为 `0`，与 `num_days_from_sunday()` 对齐。
            let bit = if is_weekday && v == 7 { 0 } else { v };
            mask |= 1u64 << bit;
            v = v.saturating_add(step);
        }
    }

    if mask == 0 {
        return Err(format!("Cron 字段无任何有效取值: `{expr}`"));
    }
    Ok(CronField { mask, wildcard })
}

fn advance_to_next_month(dt: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (year, month) = if dt.month() == 12 {
        (dt.year() + 1, 1)
    } else {
        (dt.year(), dt.month() + 1)
    };
    NaiveDate::from_ymd_opt(year, month, 1)?
        .and_hms_opt(0, 0, 0)
        .map(|ndt| Utc.from_utc_datetime(&ndt))
}

fn advance_to_next_day(dt: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let next_date = dt.date_naive().succ_opt()?;
    next_date
        .and_hms_opt(0, 0, 0)
        .map(|ndt| Utc.from_utc_datetime(&ndt))
}

fn advance_to_next_hour(dt: DateTime<Utc>) -> DateTime<Utc> {
    let truncated = dt
        .with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(dt);
    truncated + Duration::hours(1)
}

/// 计算指定时刻之后最近一次符合 5 段 Cron 表达式的触发时间（支持最长跨 4 年检索含闰日/年度计划）。
pub fn next_cron_occurrence(expr: &str, after: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(format!("Cron 表达式必须为 5 段，实际收到: `{expr}`"));
    }

    let minute_f = parse_field(parts[0], 0, 59, false)?;
    let hour_f = parse_field(parts[1], 0, 23, false)?;
    let day_f = parse_field(parts[2], 1, 31, false)?;
    let month_f = parse_field(parts[3], 1, 12, false)?;
    let weekday_f = parse_field(parts[4], 0, 7, true)?;

    let base_secs = after.timestamp() - after.timestamp().rem_euclid(60) + 60;
    let mut cursor =
        DateTime::<Utc>::from_timestamp(base_secs, 0).ok_or_else(|| "时间戳溢出".to_string())?;
    let max_year = cursor.year() + 5;

    // 按月 -> 日 -> 时 -> 分逐层跳步推进，兼顾跨年/2 月 29 日与极低耗时。
    while cursor.year() <= max_year {
        if !month_f.contains(cursor.month()) {
            cursor = advance_to_next_month(cursor).ok_or_else(|| "日期推进溢出".to_string())?;
            continue;
        }
        let dom_ok = day_f.contains(cursor.day());
        let dow_ok = weekday_f.contains(cursor.weekday().num_days_from_sunday());
        // 对齐标准 Vixie Cron：若日与周均显式受限则取并集，否则取交集。
        let date_ok = if !day_f.wildcard && !weekday_f.wildcard {
            dom_ok || dow_ok
        } else {
            dom_ok && dow_ok
        };
        if !date_ok {
            cursor = advance_to_next_day(cursor).ok_or_else(|| "日期推进溢出".to_string())?;
            continue;
        }
        if !hour_f.contains(cursor.hour()) {
            cursor = advance_to_next_hour(cursor);
            continue;
        }
        if !minute_f.contains(cursor.minute()) {
            cursor += Duration::minutes(1);
            continue;
        }
        return Ok(cursor);
    }

    Err(format!("在未来 5 年内未找到匹配的触发时刻: `{expr}`"))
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
        // 校验所有逗号项，即使前项命中 `*` 也不应放过后续非法项。
        assert!(next_cron_occurrence("*,99 * * * *", base).is_err());
        // 区间倒置应报错。
        assert!(next_cron_occurrence("10-5 * * * *", base).is_err());
    }

    #[test]
    fn cron_supports_sunday_7_range_step_and_yearly_schedules() {
        let monday = Utc.with_ymd_and_hms(2026, 6, 1, 10, 0, 0).unwrap();
        let sun = next_cron_occurrence("0 9 * * 7", monday).unwrap();
        assert_eq!(sun, Utc.with_ymd_and_hms(2026, 6, 7, 9, 0, 0).unwrap());

        let range_step = next_cron_occurrence("10-30/10 10 * * *", monday).unwrap();
        assert_eq!(
            range_step,
            Utc.with_ymd_and_hms(2026, 6, 1, 10, 10, 0).unwrap()
        );

        let yearly = next_cron_occurrence("0 0 1 1 *", monday).unwrap();
        assert_eq!(yearly, Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap());

        let leap = next_cron_occurrence("0 0 29 2 *", monday).unwrap();
        assert_eq!(leap, Utc.with_ymd_and_hms(2028, 2, 29, 0, 0, 0).unwrap());
    }
}
