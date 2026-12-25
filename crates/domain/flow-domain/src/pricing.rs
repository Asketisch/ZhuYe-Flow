//! 模型费率卡与 Token 成本核算投影。
//!
//! 计价口径（对标"上报金额优先"策略）：
//! 1. 若用量自带 `cost_usd` 上报金额（> 0），直接采信上报值（`Reported`）；
//! 2. 否则按费率卡匹配 `(provider, model)`：精确匹配优先，`(provider, '*')` 通配兜底，
//!    取 `effective_from` 不晚于决算时点的最新条目，按输入/输出/缓存读写四项分别计价（`RateCard`）；
//! 3. 均未命中时仅累计 Token 计数，不计价（`Unknown`），并在覆盖率中如实呈现。

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// 费率卡条目：某执行器下某模型的每百万 Token 公价（USD）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPricing {
    /// 数据库主键标识（新建请求可省略，查询结果返回供前端编辑/删除使用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub provider: String,
    pub model: String,
    pub input_per_m_usd: f64,
    pub output_per_m_usd: f64,
    pub cache_read_per_m_usd: f64,
    pub cache_write_per_m_usd: f64,
    pub currency: String,
    pub source: String,
    pub note: String,
    /// 生效时点；决算时取不晚于该时点的最新条目。
    pub effective_from: String,
}

/// 一条按 `(provider, model)` 归组后的用量切片（来自 Run 节点或 AI 会话消息）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSlice {
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub reasoning_tokens: u64,
    /// 用量方自报的成本金额（USD）；0 表示无上报。
    pub reported_cost_usd: f64,
    /// 汇总该切片来源数（节点次数或消息条数），用于呈现。
    pub entries: u64,
}

impl UsageSlice {
    /// 从 TokenUsage JSON 解析用量切片。
    ///
    /// 这是 JSON 键名清单的唯一落点：键名与 `flow_protocol::TokenUsage` 的
    /// serde 字段一一对应，经由该结构反序列化，新增 token 维度时无需在此追改。
    /// 空 provider/model 归一为 `unknown`，与 SQL 聚合口径一致。
    pub fn from_json(value: &serde_json::Value, entries: u64) -> Self {
        let u: flow_protocol::TokenUsage =
            serde_json::from_value(value.clone()).unwrap_or_default();
        Self {
            provider: if u.provider.is_empty() {
                "unknown".to_string()
            } else {
                u.provider
            },
            model: if u.model.is_empty() {
                "unknown".to_string()
            } else {
                u.model
            },
            input_tokens: u.input_tokens,
            output_tokens: u.output_tokens,
            cache_read_tokens: u.cache_read_tokens,
            cache_write_tokens: u.cache_write_tokens,
            reasoning_tokens: u.reasoning_tokens,
            reported_cost_usd: u.cost_usd,
            entries,
        }
    }
}

/// 单个用量切片的成本投影结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CostLine {
    #[serde(flatten)]
    pub usage: UsageSlice,
    /// 计价来源：`reported`（上报优先）/ `rate_card`（公价回退）/ `unknown`（仅计数）。
    pub pricing_source: String,
    pub input_cost_usd: f64,
    pub output_cost_usd: f64,
    pub cache_read_cost_usd: f64,
    pub cache_write_cost_usd: f64,
    pub total_cost_usd: f64,
}

/// 成本核算汇总报告。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CostReport {
    pub rows: Vec<CostLine>,
    pub total_cost_usd: f64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_write_tokens: u64,
    /// 已计价切片的用量条目数占比（0.0–1.0），未命中费率或无上报的用量不计入分子。
    pub priced_coverage: f64,
}

/// 费率卡查询结构：按 provider 分组索引，支持精确与通配两级匹配。
#[derive(Debug, Clone, Default)]
pub struct PricingTable {
    entries: Vec<ModelPricing>,
}

/// 解析常见生效时间字符串（RFC3339 / PostgreSQL 时间戳 / `YYYY-MM-DD` 日期）为 UTC 时间戳。
fn parse_effective_ts(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0).map(|ndt| ndt.and_utc());
    }
    DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f%#z")
        .or_else(|_| DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%#z"))
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn effective_le(a: &str, b: &str) -> bool {
    match (parse_effective_ts(a), parse_effective_ts(b)) {
        (Some(ta), Some(tb)) => ta <= tb,
        _ => a <= b,
    }
}

impl PricingTable {
    /// 由仓储返回的费率条目构建查询表。
    pub fn new(entries: Vec<ModelPricing>) -> Self {
        Self { entries }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 只读访问全部费率条目（供展示与条目计数）。
    pub fn entries(&self) -> &[ModelPricing] {
        &self.entries
    }

    /// 匹配指定时点生效的费率：`(provider, model)` 精确优先，`(provider, "*")` 兜底，
    /// 同层级内取 `effective_from` 最大（最新）的一条。
    pub fn lookup(&self, provider: &str, model: &str, at: &str) -> Option<&ModelPricing> {
        if provider.is_empty() {
            return None;
        }
        let effective =
            |p: &ModelPricing| p.effective_from.is_empty() || effective_le(&p.effective_from, at);
        let better =
            |a: &ModelPricing, b: &ModelPricing| effective_le(&a.effective_from, &b.effective_from);
        // 必须严格限定同 provider，防止不同供应商同名模型或通配符串价。
        let exact = self
            .entries
            .iter()
            .filter(|p| p.provider == provider && p.model == model && effective(p))
            .reduce(|acc, p| if better(acc, p) { p } else { acc });
        let wildcard = self
            .entries
            .iter()
            .filter(|p| p.provider == provider && p.model == "*" && effective(p))
            .reduce(|acc, p| if better(acc, p) { p } else { acc });
        exact.or(wildcard)
    }
}

/// 每百万 Token 的换算系数。
const PER_MILLION: f64 = 1_000_000.0;

/// 对单个用量切片做成本投影（纯函数，不触库）。
pub fn project_cost_line(usage: &UsageSlice, table: &PricingTable, at: &str) -> CostLine {
    let mut line = CostLine {
        usage: usage.clone(),
        pricing_source: "unknown".to_string(),
        ..Default::default()
    };
    // 上报金额优先：用量方已上报成本则直接采信，不再按公价二次估算。
    if usage.reported_cost_usd > 0.0 {
        line.pricing_source = "reported".to_string();
        line.total_cost_usd = usage.reported_cost_usd;
        return line;
    }
    let Some(pricing) = table.lookup(&usage.provider, &usage.model, at) else {
        return line;
    };
    let factor = currency_factor(&pricing.currency);
    line.pricing_source = "rate_card".to_string();
    line.input_cost_usd =
        usage.input_tokens as f64 / PER_MILLION * pricing.input_per_m_usd * factor;
    line.output_cost_usd =
        usage.output_tokens as f64 / PER_MILLION * pricing.output_per_m_usd * factor;
    line.cache_read_cost_usd =
        usage.cache_read_tokens as f64 / PER_MILLION * pricing.cache_read_per_m_usd * factor;
    line.cache_write_cost_usd =
        usage.cache_write_tokens as f64 / PER_MILLION * pricing.cache_write_per_m_usd * factor;
    line.total_cost_usd = line.input_cost_usd
        + line.output_cost_usd
        + line.cache_read_cost_usd
        + line.cache_write_cost_usd;
    line
}

/// 非美元费率的统一折算系数（当前仅支持 USD 计价与 CNY 7:1 固定折算）。
fn currency_factor(currency: &str) -> f64 {
    if currency.eq_ignore_ascii_case("CNY") {
        1.0 / 7.0
    } else {
        1.0
    }
}

/// 将一组用量切片投影为成本核算汇总报告。
pub fn build_cost_report(slices: &[UsageSlice], table: &PricingTable, at: &str) -> CostReport {
    let mut report = CostReport::default();
    let mut total_entries = 0u64;
    let mut priced_entries = 0u64;
    for slice in slices {
        let line = project_cost_line(slice, table, at);
        report.total_cost_usd += line.total_cost_usd;
        report.total_input_tokens += line.usage.input_tokens;
        report.total_output_tokens += line.usage.output_tokens;
        report.total_cache_read_tokens += line.usage.cache_read_tokens;
        report.total_cache_write_tokens += line.usage.cache_write_tokens;
        total_entries += line.usage.entries;
        if line.pricing_source != "unknown" {
            priced_entries += line.usage.entries;
        }
        report.rows.push(line);
    }
    report.priced_coverage = if total_entries == 0 {
        0.0
    } else {
        priced_entries as f64 / total_entries as f64
    };
    report.rows.sort_by(|a, b| {
        b.total_cost_usd
            .partial_cmp(&a.total_cost_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    report
}

/// 便捷构造：按费率构建查表用条目。
pub fn pricing_entry(
    provider: &str,
    model: &str,
    input_per_m_usd: f64,
    output_per_m_usd: f64,
    cache_read_per_m_usd: f64,
    cache_write_per_m_usd: f64,
    effective_from: &str,
) -> ModelPricing {
    ModelPricing {
        id: None,
        provider: provider.to_string(),
        model: model.to_string(),
        input_per_m_usd,
        output_per_m_usd,
        cache_read_per_m_usd,
        cache_write_per_m_usd,
        currency: "USD".to_string(),
        source: "public".to_string(),
        note: String::new(),
        effective_from: effective_from.to_string(),
    }
}

/// 按 `(provider, model)` 键快速索引费率（供调用方做展示侧核对）。
pub fn pricing_index(table: &PricingTable) -> HashMap<(String, String), ModelPricing> {
    table
        .entries
        .iter()
        .cloned()
        .map(|p| ((p.provider.clone(), p.model.clone()), p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(provider: &str, model: &str, input: u64, output: u64) -> UsageSlice {
        UsageSlice {
            provider: provider.to_string(),
            model: model.to_string(),
            input_tokens: input,
            output_tokens: output,
            entries: 1,
            ..Default::default()
        }
    }

    #[test]
    fn reported_amount_takes_precedence_over_rate_card() {
        let table = PricingTable::new(vec![pricing_entry(
            "zhuye",
            "gpt-x",
            1.0,
            2.0,
            0.0,
            0.0,
            "2026-01-01",
        )]);
        let mut s = slice("zhuye", "gpt-x", 1_000_000, 1_000_000);
        s.reported_cost_usd = 0.5;
        let line = project_cost_line(&s, &table, "2026-06-01");
        assert_eq!(line.pricing_source, "reported");
        assert_eq!(line.total_cost_usd, 0.5);
    }

    #[test]
    fn rate_card_prices_four_token_categories() {
        let table = PricingTable::new(vec![pricing_entry(
            "zhuye",
            "gpt-x",
            1.0,
            2.0,
            0.1,
            0.2,
            "2026-01-01",
        )]);
        let mut s = slice("zhuye", "gpt-x", 1_000_000, 500_000);
        s.cache_read_tokens = 2_000_000;
        s.cache_write_tokens = 100_000;
        let line = project_cost_line(&s, &table, "2026-06-01");
        assert_eq!(line.pricing_source, "rate_card");
        assert!((line.input_cost_usd - 1.0).abs() < 1e-9);
        assert!((line.output_cost_usd - 1.0).abs() < 1e-9);
        assert!((line.cache_read_cost_usd - 0.2).abs() < 1e-9);
        assert!((line.cache_write_cost_usd - 0.02).abs() < 1e-9);
        assert!((line.total_cost_usd - 2.22).abs() < 1e-9);
    }

    #[test]
    fn wildcard_entry_falls_back_when_exact_missing() {
        let table = PricingTable::new(vec![pricing_entry(
            "zhuye",
            "*",
            3.0,
            3.0,
            0.0,
            0.0,
            "2026-01-01",
        )]);
        let line = project_cost_line(&slice("zhuye", "gpt-y", 1_000_000, 0), &table, "2026-06-01");
        assert_eq!(line.pricing_source, "rate_card");
        assert!((line.total_cost_usd - 3.0).abs() < 1e-9);
    }

    #[test]
    fn unmatched_usage_counts_without_pricing() {
        let table = PricingTable::new(vec![pricing_entry(
            "zhuye",
            "gpt-x",
            1.0,
            1.0,
            0.0,
            0.0,
            "2026-01-01",
        )]);
        let line = project_cost_line(&slice("other", "m", 999_999, 0), &table, "2026-06-01");
        assert_eq!(line.pricing_source, "unknown");
        assert_eq!(line.total_cost_usd, 0.0);
        assert_eq!(line.usage.input_tokens, 999_999);
    }

    #[test]
    fn lookup_picks_latest_effective_entry_at_or_before() {
        let table = PricingTable::new(vec![
            pricing_entry("zhuye", "gpt-x", 1.0, 1.0, 0.0, 0.0, "2026-01-01"),
            pricing_entry("zhuye", "gpt-x", 2.0, 2.0, 0.0, 0.0, "2026-03-01"),
            pricing_entry("zhuye", "gpt-x", 9.0, 9.0, 0.0, 0.0, "2027-01-01"),
        ]);
        let line = project_cost_line(&slice("zhuye", "gpt-x", 1_000_000, 0), &table, "2026-06-01");
        assert!(
            (line.total_cost_usd - 2.0).abs() < 1e-9,
            "应取 2026-03-01 价"
        );
    }

    #[test]
    fn cost_report_includes_coverage_and_sorted_rows() {
        let table = PricingTable::new(vec![pricing_entry(
            "zhuye",
            "gpt-x",
            1.0,
            1.0,
            0.0,
            0.0,
            "2026-01-01",
        )]);
        let s1 = slice("zhuye", "gpt-x", 1_000_000, 0);
        let s2 = slice("ghost", "nope", 500_000, 0);
        let report = build_cost_report(&[s2, s1], &table, "2026-06-01");
        assert!((report.total_cost_usd - 1.0).abs() < 1e-9);
        assert!((report.priced_coverage - 0.5).abs() < 1e-9);
        assert_eq!(report.rows[0].usage.provider, "zhuye", "计价行排前");
        assert_eq!(report.rows[1].pricing_source, "unknown");
        assert_eq!(report.total_input_tokens, 1_500_000);
    }

    #[test]
    fn add_assign_keeps_first_nonempty_attribution() {
        use flow_protocol::TokenUsage;
        let mut total = TokenUsage::default();
        let a = TokenUsage {
            input_tokens: 10,
            provider: "zhuye".to_string(),
            model: "gpt-x".to_string(),
            ..Default::default()
        };
        total.add_assign(&a);
        let b = TokenUsage {
            output_tokens: 5,
            provider: "other".to_string(),
            model: "m2".to_string(),
            ..Default::default()
        };
        total.add_assign(&b);
        assert_eq!(total.provider, "zhuye");
        assert_eq!(total.model, "gpt-x");
        assert_eq!(total.input_tokens, 10);
        assert_eq!(total.output_tokens, 5);
    }

    #[test]
    fn usage_slice_from_json_is_the_single_key_parser() {
        let raw = serde_json::json!({
            "input_tokens": 100, "output_tokens": 50,
            "cache_read_tokens": 10, "cache_write_tokens": 5,
            "reasoning_tokens": 3, "cost_usd": 0.2,
            "provider": "zhuye", "model": "gpt-x"
        });
        let s = UsageSlice::from_json(&raw, 2);
        assert_eq!(s.provider, "zhuye");
        assert_eq!(s.input_tokens, 100);
        assert_eq!(s.reported_cost_usd, 0.2);
        assert_eq!(s.entries, 2);
        // 空/缺失归属归一为 unknown，与 SQL 聚合口径一致。
        let legacy = UsageSlice::from_json(&serde_json::json!({"input_tokens": 1}), 1);
        assert_eq!(legacy.provider, "unknown");
        assert_eq!(legacy.model, "unknown");
        assert_eq!(legacy.reported_cost_usd, 0.0);
    }

    #[test]
    fn legacy_usage_json_deserializes_without_attribution() {
        use flow_protocol::TokenUsage;
        let legacy: TokenUsage = serde_json::from_str(r#"{"input_tokens":1,"output_tokens":2,"cache_read_tokens":0,"cache_write_tokens":0,"reasoning_tokens":0,"cost_usd":0.1}"#).unwrap();
        assert_eq!(legacy.provider, "");
        assert_eq!(legacy.model, "");
    }

    #[test]
    fn lookup_isolates_provider_and_scales_cny_components() {
        let mut p_cny = pricing_entry("deepseek", "v3", 7.0, 14.0, 0.7, 7.0, "2026-01-01");
        p_cny.currency = "CNY".to_string();
        let p_other = pricing_entry("openai", "v3", 100.0, 100.0, 0.0, 0.0, "2026-01-01");
        let table = PricingTable::new(vec![p_cny, p_other]);

        let mut s = slice("deepseek", "v3", 1_000_000, 1_000_000);
        s.cache_read_tokens = 1_000_000;
        let line = project_cost_line(&s, &table, "2026-06-01T00:00:00Z");
        assert!((line.input_cost_usd - 1.0).abs() < 1e-9);
        assert!((line.output_cost_usd - 2.0).abs() < 1e-9);
        assert!((line.cache_read_cost_usd - 0.1).abs() < 1e-9);
        assert!((line.total_cost_usd - 3.1).abs() < 1e-9);

        // 其他供应商不应误命中 deepseek/openai 费率
        let miss = project_cost_line(
            &slice("anthropic", "v3", 1_000_000, 0),
            &table,
            "2026-06-01",
        );
        assert_eq!(miss.pricing_source, "unknown");
    }
}
