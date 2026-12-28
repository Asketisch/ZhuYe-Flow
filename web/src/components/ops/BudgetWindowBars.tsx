import type { I18nDict } from "../../i18n/translations";
import type { AnalyticsOverview } from "../../types/flow";

interface Props {
  dict: I18nDict;
  analytics: AnalyticsOverview | null;
  dailyBudgetUsd?: number;
  weeklyBudgetUsd?: number;
}

/** 双窗口成本预算进度条（24h / 7d），超 80% 提示低饱和 warning 微信号。 */
export function BudgetWindowBars({
  dict,
  analytics,
  dailyBudgetUsd = 5,
  weeklyBudgetUsd = 25,
}: Props) {
  if (!analytics) return null;
  const trend = analytics.trend ?? [];
  const last1 = trend.slice(-1).reduce((s, t) => s + (t.cost_usd || 0), 0);
  const last7 = trend.slice(-7).reduce((s, t) => s + (t.cost_usd || 0), 0);

  const renderBar = (label: string, spent: number, cap: number) => {
    const pct = Math.min(100, cap > 0 ? Math.round((spent / cap) * 100) : 0);
    const hot = pct >= 80;
    return (
      <div style={{ display: "grid", gap: 4 }}>
        <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.75rem" }}>
          <span style={{ color: "var(--text-secondary)" }}>{label}</span>
          <span style={{ fontFamily: "var(--font-mono)", color: hot ? "var(--status-warning)" : "var(--text-muted)" }}>
            ${spent.toFixed(3)} / ${cap.toFixed(2)} ({pct}%)
          </span>
        </div>
        <div style={{ height: 6, borderRadius: 999, background: "var(--bg-subtle)", overflow: "hidden" }}>
          <div
            style={{
              height: "100%",
              width: `${pct}%`,
              borderRadius: 999,
              background: hot ? "var(--status-warning)" : "var(--accent-primary)",
              transition: "width 0.25s ease",
            }}
          />
        </div>
      </div>
    );
  };

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
      <strong style={{ fontSize: "0.92rem" }}>{dict.budgetWindowTitle}</strong>
      {renderBar(dict.budgetDailyLabel, last1, dailyBudgetUsd)}
      {renderBar(dict.budgetWeeklyLabel, last7, weeklyBudgetUsd)}
    </div>
  );
}
