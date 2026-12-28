import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { RunStatusMatrixCard } from "../components/dashboard/RunStatusMatrixCard";
import { BudgetWindowBars } from "../components/ops/BudgetWindowBars";
import { IconDownload } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type {
  AnalyticsOverview,
  ApprovalRecord,
  ProjectRecord,
  RunRecord,
  WorkflowMetricRow,
  WorkflowRecord,
} from "../types/flow";

interface Props {
  dict: I18nDict;
  projects: ProjectRecord[];
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  runs: RunRecord[];
  approvals: ApprovalRecord[];
  onOpenRun: (runId: string) => void;
  onOpenApprovals: () => void;
  onOpenWorkflow?: (workflowId: string) => void;
  onRefresh: () => void;
}

export function DashboardPage({
  dict,
  activeProjectId,
  workflows,
  runs,
  approvals,
  onOpenRun,
  onOpenApprovals,
  onOpenWorkflow,
  onRefresh,
}: Props) {
  const ui = useUiFeedback();
  const [days, setDays] = useState(30);
  const [scopeGlobal, setScopeGlobal] = useState(false);
  const [chartMetric, setChartMetric] = useState<"runs" | "tokens">("runs");
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [projDesc, setProjDesc] = useState("");

  const [analytics, setAnalytics] = useState<AnalyticsOverview | null>(null);
  const [metrics, setMetrics] = useState<WorkflowMetricRow[]>([]);

  useEffect(() => {
    const pidParam = scopeGlobal ? undefined : activeProjectId || undefined;
    void Promise.all([
      flowApi.getAnalytics(pidParam, days).then(setAnalytics).catch(() => setAnalytics(null)),
      flowApi.getWorkflowMetrics(pidParam, days).then((r) => setMetrics(r.items || [])).catch(() => setMetrics([])),
    ]);
  }, [activeProjectId, scopeGlobal, days, runs.length]);

  async function handleCreateProject() {
    if (!slug.trim() || !name.trim()) {
      ui.error("请填写项目 Slug 与名称");
      return;
    }
    try {
      await flowApi.createProject(slug.trim(), name.trim(), projDesc.trim());
      setSlug("");
      setName("");
      setProjDesc("");
      ui.success("项目创建成功");
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleCloneBlueprint(wfId: string) {
    if (!activeProjectId) {
      ui.error("请先在顶部选择目标项目空间");
      return;
    }
    try {
      const cloned = await flowApi.cloneWorkflow(wfId, activeProjectId, true);
      ui.success(`已基于蓝图派生「${cloned.name}」`);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  function exportReport(format: "csv" | "json") {
    if (!analytics) return;
    let content = "";
    let mime = "application/json";
    if (format === "json") {
      content = JSON.stringify({ days, scope: scopeGlobal ? "global" : activeProjectId, analytics, metrics }, null, 2);
    } else {
      mime = "text/csv;charset=utf-8";
      const rows = [
        ["workflow_key", "workflow_name", "total_runs", "succeeded_runs", "failed_runs", "success_rate", "avg_duration_ms", "reworks", "tokens", "cost_usd"].join(","),
        ...metrics.map((m) =>
          [
            m.workflow_key,
            `"${m.workflow_name.replace(/"/g, '""')}"`,
            m.total_runs,
            m.succeeded_runs,
            m.failed_runs,
            (m.success_rate * 100).toFixed(1) + "%",
            m.avg_duration_ms,
            m.total_reworks,
            m.total_input_tokens + m.total_output_tokens,
            m.total_cost_usd.toFixed(4),
          ].join(","),
        ),
      ];
      content = rows.join("\n");
    }
    const blob = new Blob([content], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `zhuye-flow-analytics-${days}d.${format}`;
    a.click();
    URL.revokeObjectURL(url);
  }

  const blueprints = workflows.filter((w) => w.is_blueprint);
  const trend = (analytics?.trend || []).slice(-20);
  const maxTrendVal = Math.max(
    1,
    ...trend.map((t) => (chartMetric === "runs" ? t.total : t.tokens)),
  );

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      {/* 控制筛选与导出条 */}
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          {[7, 14, 30, 90].map((d) => (
            <button
              key={d}
              className={`zf-btn ${days === d ? "zf-btn-primary" : ""}`}
              style={{ padding: "0.26rem 0.65rem", fontSize: "0.78rem" }}
              onClick={() => setDays(d)}
            >
              近 {d} 天
            </button>
          ))}
          <button
            className={`zf-btn ${!scopeGlobal ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.26rem 0.65rem", fontSize: "0.78rem" }}
            onClick={() => setScopeGlobal(false)}
          >
            当前项目
          </button>
          <button
            className={`zf-btn ${scopeGlobal ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.26rem 0.65rem", fontSize: "0.78rem" }}
            onClick={() => setScopeGlobal(true)}
          >
            {dict.allProjects}
          </button>
        </div>

        <div style={{ display: "flex", gap: 6 }}>
          <button className="zf-btn" onClick={() => exportReport("csv")} disabled={!analytics}>
            <IconDownload size={13} /> {dict.exportCsv}
          </button>
          <button className="zf-btn" onClick={() => exportReport("json")} disabled={!analytics}>
            <IconDownload size={13} /> {dict.exportJson}
          </button>
        </div>
      </div>

      {/* 顶部核心 KPI 卡片 */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(210px, 1fr))", gap: "0.85rem" }}>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.79rem", display: "flex", alignItems: "center", gap: 6 }}>
            {approvals.length > 0 && (
              <span style={{ width: 6, height: 6, borderRadius: "999px", background: "var(--status-warning)", display: "inline-block" }} />
            )}
            {dict.navApprovals}
          </div>
          <div style={{ fontSize: "1.65rem", fontWeight: 700, color: "var(--text-primary)", margin: "0.2rem 0" }}>{approvals.length}</div>
          <button className="zf-btn" onClick={onOpenApprovals}>处理待我确认</button>
        </div>

        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.79rem" }}>活跃工作流 / SOP</div>
          <div style={{ fontSize: "1.65rem", fontWeight: 700, margin: "0.2rem 0" }}>{workflows.length}</div>
          <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>含 {blueprints.length} 套通用蓝图</div>
        </div>

        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.79rem" }}>{days}天运行 / 成功率</div>
          <div style={{ fontSize: "1.65rem", fontWeight: 700, margin: "0.2rem 0" }}>
            {analytics ? `${analytics.total_runs} · ${(analytics.success_rate * 100).toFixed(0)}%` : runs.length}
          </div>
          <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>
            成功 {analytics?.succeeded_runs ?? 0} · 失败 {analytics?.failed_runs ?? 0} · 返工 {analytics?.total_reworks ?? 0}
          </div>
        </div>

        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.79rem" }}>交付周期 / MR & 成本</div>
          <div style={{ fontSize: "1.65rem", fontWeight: 700, margin: "0.2rem 0" }}>
            ${analytics ? analytics.total_cost_usd.toFixed(3) : "0.000"}
          </div>
          <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>
            P50 {analytics?.delivery?.p50_execution_ms ?? analytics?.avg_duration_ms ?? 0}ms · P95 {analytics?.delivery?.p95_execution_ms ?? 0}ms · MR {analytics?.delivery?.merged_mrs ?? 0}/{analytics?.delivery?.open_mrs ?? 0}
          </div>
        </div>
      </div>

      {/* Token 缓存与单需求成本细节条 */}
      {analytics && (
        <div className="zf-card" style={{ display: "flex", gap: "1.2rem", flexWrap: "wrap", fontSize: "0.8rem", alignItems: "center" }}>
          <span>输入 Tokens: <strong>{analytics.total_input_tokens.toLocaleString()}</strong></span>
          <span>输出 Tokens: <strong>{analytics.total_output_tokens.toLocaleString()}</strong></span>
          <span>缓存命中 Cache Read: <strong>{analytics.total_cache_read_tokens.toLocaleString()}</strong></span>
          <span>已交付关闭需求: <strong>{analytics.delivery?.closed_issues ?? 0}</strong></span>
          <span>单需求均耗 Tokens: <strong>{Math.round(analytics.delivery?.tokens_per_issue ?? 0).toLocaleString()}</strong></span>
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "1.5fr 1fr", gap: "0.85rem", alignItems: "start" }}>
        <RunStatusMatrixCard dict={dict} runs={runs} onOpenRun={onOpenRun} />
        <BudgetWindowBars dict={dict} analytics={analytics} />
      </div>

      {/* 交互式趋势图 */}
      {trend.length > 0 && (
        <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
            <strong style={{ fontSize: "0.92rem" }}>近 {trend.length} 日执行趋势</strong>
            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
              {hoverIdx !== null && trend[hoverIdx] && (
                <span className="zf-badge">
                  {trend[hoverIdx].day}: {trend[hoverIdx].total} runs (✓{trend[hoverIdx].succeeded} / ✗{trend[hoverIdx].failed}) · {trend[hoverIdx].tokens} tok (${trend[hoverIdx].cost_usd.toFixed(3)})
                </span>
              )}
              <button className={`zf-btn ${chartMetric === "runs" ? "zf-btn-primary" : ""}`} style={{ fontSize: "0.75rem", padding: "0.2rem 0.55rem" }} onClick={() => setChartMetric("runs")}>
                运行次数
              </button>
              <button className={`zf-btn ${chartMetric === "tokens" ? "zf-btn-primary" : ""}`} style={{ fontSize: "0.75rem", padding: "0.2rem 0.55rem" }} onClick={() => setChartMetric("tokens")}>
                Token 消耗
              </button>
            </div>
          </div>
          <svg viewBox="0 0 720 150" style={{ width: "100%", height: 150 }}>
            {trend.map((pt, i) => {
              const x = 14 + i * (692 / Math.max(1, trend.length));
              const w = Math.max(10, Math.min(28, 600 / Math.max(1, trend.length)));
              if (chartMetric === "runs") {
                const okH = Math.round((pt.succeeded / maxTrendVal) * 112);
                const failH = Math.round((pt.failed / maxTrendVal) * 112);
                return (
                  <g key={pt.day} onMouseEnter={() => setHoverIdx(i)} onMouseLeave={() => setHoverIdx(null)} style={{ cursor: "pointer" }}>
                    <rect x={x} y={122 - okH - failH} width={w} height={failH} rx={2} fill="var(--status-danger)" opacity={0.85} />
                    <rect x={x} y={122 - okH} width={w} height={okH} rx={2} fill="var(--accent-primary)" />
                    <text x={x + w / 2} y={140} fontSize="8.5" textAnchor="middle" fill="var(--text-muted)">
                      {pt.day.slice(5)}
                    </text>
                  </g>
                );
              }
              const h = Math.max(2, Math.round((pt.tokens / maxTrendVal) * 112));
              return (
                <g key={pt.day} onMouseEnter={() => setHoverIdx(i)} onMouseLeave={() => setHoverIdx(null)} style={{ cursor: "pointer" }}>
                  <rect x={x} y={122 - h} width={w} height={h} rx={2} fill="var(--text-secondary)" />
                  <text x={x + w / 2} y={140} fontSize="8.5" textAnchor="middle" fill="var(--text-muted)">
                    {pt.day.slice(5)}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>
      )}

      {/* 业务域汇总报表 + 快速创建项目 */}
      <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr", gap: "0.85rem" }}>
        <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
          <strong style={{ fontSize: "0.92rem" }}>业务域统计报表</strong>
          {analytics?.by_domain && analytics.by_domain.length > 0 ? (
            <table className="zf-table">
              <thead>
                <tr>
                  <th>业务域</th>
                  <th>项目</th>
                  <th>运行数</th>
                  <th>成功</th>
                  <th>MR</th>
                  <th>P50</th>
                  <th>Tokens</th>
                </tr>
              </thead>
              <tbody>
                {analytics.by_domain.map((bd, idx) => (
                  <tr key={bd.domain_id ?? idx}>
                    <td><strong>{bd.domain_name}</strong></td>
                    <td>{bd.project_count}</td>
                    <td>{bd.total_runs}</td>
                    <td>{bd.succeeded_runs}</td>
                    <td>{bd.merged_mrs}</td>
                    <td>{bd.p50_cycle_ms}ms</td>
                    <td>{bd.total_tokens.toLocaleString()}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>暂无业务域统计，可在「个人与治理」建立业务域分类。</div>
          )}
        </div>

        <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
          <strong style={{ fontSize: "0.92rem" }}>{dict.createProject}</strong>
          <input className="zf-input" placeholder="slug (如 mobile-sdk)" value={slug} onChange={(e) => setSlug(e.target.value)} />
          <input className="zf-input" placeholder="项目名称 (如 Mobile SDK)" value={name} onChange={(e) => setName(e.target.value)} />
          <input className="zf-input" placeholder="项目简介（可选）" value={projDesc} onChange={(e) => setProjDesc(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={() => void handleCreateProject()}>
            创建并初始化项目
          </button>
        </div>
      </div>

      {/* 工作流效能排行 + 通用蓝图 + 最近 Run */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(300px, 1fr))", gap: "0.85rem" }}>
        <div className="zf-card" style={{ display: "grid", gap: "0.5rem" }}>
          <strong style={{ fontSize: "0.92rem" }}>工作流效能明细（点击跳转 Studio）</strong>
          {metrics.length === 0 && <div style={{ color: "var(--text-muted)", fontSize: "0.82rem" }}>暂无运行统计</div>}
          {metrics.map((m) => (
            <div
              key={m.workflow_id}
              onClick={() => onOpenWorkflow?.(m.workflow_id)}
              style={{
                borderBottom: "1px solid var(--border-subtle)",
                paddingBottom: "0.4rem",
                fontSize: "0.8rem",
                cursor: onOpenWorkflow ? "pointer" : "default",
                display: "grid",
                gap: 4,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong>{m.workflow_name}</strong>
                <span>{m.total_runs} runs · {(m.success_rate * 100).toFixed(0)}%</span>
              </div>
              <div style={{ height: 4, background: "var(--bg-subtle)", borderRadius: 4, overflow: "hidden" }}>
                <div style={{ width: `${Math.round(m.success_rate * 100)}%`, height: "100%", background: "var(--status-success)" }} />
              </div>
              <div style={{ fontSize: "0.73rem", color: "var(--text-muted)" }}>
                avg {m.avg_duration_ms}ms · rework {m.total_reworks} · ${(m.total_cost_usd || 0).toFixed(3)}
              </div>
            </div>
          ))}
        </div>

        <div className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "start" }}>
          <strong style={{ fontSize: "0.92rem" }}>团队标准 SOP 蓝图库</strong>
          {blueprints.map((bp) => (
            <div key={bp.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, paddingBottom: "0.4rem", borderBottom: "1px solid var(--border-subtle)" }}>
              <div>
                <div style={{ fontWeight: 500, fontSize: "0.85rem" }}>{bp.name}</div>
                <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>{bp.key}</div>
              </div>
              <button className="zf-btn" style={{ fontSize: "0.76rem" }} onClick={() => void handleCloneBlueprint(bp.id)}>
                {dict.cloneExtends}
              </button>
            </div>
          ))}
        </div>

        <div className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "start" }}>
          <strong style={{ fontSize: "0.92rem" }}>最近运行实例</strong>
          {runs.slice(0, 8).map((r) => (
            <div key={r.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", borderBottom: "1px solid var(--border-subtle)", paddingBottom: "0.35rem" }}>
              <div>
                <span style={{ fontWeight: 500, fontSize: "0.84rem" }}>{r.workflow_snapshot.workflow.name}</span>
                <span className="zf-badge" style={{ marginLeft: 8 }}>{r.status}</span>
              </div>
              <button className="zf-btn" style={{ fontSize: "0.75rem" }} onClick={() => onOpenRun(r.id)}>详情</button>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
