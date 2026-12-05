import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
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
  onRefresh,
}: Props) {
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [analytics, setAnalytics] = useState<AnalyticsOverview | null>(null);
  const [metrics, setMetrics] = useState<WorkflowMetricRow[]>([]);
  const [msg, setMsg] = useState<string | null>(null);

  useEffect(() => {
    void Promise.all([
      flowApi.getAnalytics(activeProjectId || undefined, 30).then(setAnalytics).catch(() => setAnalytics(null)),
      flowApi.getWorkflowMetrics(activeProjectId || undefined, 30).then((r) => setMetrics(r.items || [])).catch(() => setMetrics([])),
    ]);
  }, [activeProjectId, runs.length]);

  async function handleCreateProject() {
    if (!slug.trim() || !name.trim()) return;
    setMsg(null);
    try {
      await flowApi.createProject(slug.trim(), name.trim());
      setSlug("");
      setName("");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleCloneBlueprint(wfId: string) {
    if (!activeProjectId) {
      setMsg("请先选择或创建一个项目空间");
      return;
    }
    try {
      await flowApi.cloneWorkflow(wfId, activeProjectId, true);
      setMsg("已基于该通用 SOP 蓝图派生到当前项目！");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  const blueprints = workflows.filter((w) => w.is_blueprint);

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(195px, 1fr))", gap: "0.85rem" }}>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>{dict.navApprovals}</div>
          <div style={{ fontSize: "1.7rem", fontWeight: 700, color: "var(--accent-amber)", margin: "0.2rem 0" }}>{approvals.length}</div>
          <button className="zf-btn" onClick={onOpenApprovals}>处理待我确认</button>
        </div>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>活跃工作流 / SOP</div>
          <div style={{ fontSize: "1.7rem", fontWeight: 700, margin: "0.2rem 0" }}>{workflows.length}</div>
          <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>含 {blueprints.length} 套通用蓝图</div>
        </div>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>30 天运行总数 / 成功率</div>
          <div style={{ fontSize: "1.7rem", fontWeight: 700, margin: "0.2rem 0" }}>
            {analytics ? `${analytics.total_runs} · ${(analytics.success_rate * 100).toFixed(0)}%` : runs.length}
          </div>
          <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
            运行中 {analytics?.active_runs ?? runs.filter((r) => r.status === "running").length} · 待批 {analytics?.waiting_approvals ?? approvals.length}
          </div>
        </div>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>累计 Token 与估算花费</div>
          <div style={{ fontSize: "1.7rem", fontWeight: 700, color: "var(--status-success)", margin: "0.2rem 0" }}>
            ${(analytics?.total_cost_usd ?? 0).toFixed(2)}
          </div>
          <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
            {((analytics?.total_input_tokens ?? 0) + (analytics?.total_output_tokens ?? 0)).toLocaleString()} tokens · P50 {((analytics?.delivery?.p50_execution_ms ?? analytics?.avg_duration_ms ?? 0) / 1000).toFixed(1)}s · MR 合并 {analytics?.delivery?.merged_mrs ?? 0}
          </div>
        </div>
      </div>

      {analytics?.trend && analytics.trend.length > 0 && (
        <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>近 30 天运行与成功趋势图</strong>
            <span style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
              P95 交付耗时 {((analytics.delivery?.p95_execution_ms ?? 0) / 1000).toFixed(1)}s · 已关闭需求 {analytics.delivery?.closed_issues ?? 0} · 单需求均值 {Math.round(analytics.delivery?.tokens_per_issue ?? 0).toLocaleString()} tok
            </span>
          </div>
          <svg viewBox="0 0 640 120" style={{ width: "100%", height: 120, background: "var(--bg-canvas)", borderRadius: 8, padding: 6 }}>
            {(() => {
              const pts = analytics.trend.slice(-16);
              const maxTotal = Math.max(1, ...pts.map((p) => p.total));
              const step = 620 / Math.max(1, pts.length);
              return pts.map((pt, idx) => {
                const h = Math.max(4, Math.round((pt.total / maxTotal) * 84));
                const sh = Math.round((pt.succeeded / maxTotal) * 84);
                const x = 10 + idx * step;
                const w = Math.max(8, step - 6);
                return (
                  <g key={pt.day}>
                    <rect x={x} y={96 - h} width={w} height={h} rx={3} fill="rgba(245,158,11,0.35)" />
                    <rect x={x} y={96 - sh} width={w} height={sh} rx={3} fill="var(--status-success)" />
                    <text x={x + w / 2} y={112} fontSize="9" textAnchor="middle" fill="var(--text-muted)">
                      {pt.day.slice(5)}
                    </text>
                  </g>
                );
              });
            })()}
          </svg>
        </section>
      )}

      {analytics?.by_domain && analytics.by_domain.length > 0 && (
        <section className="zf-card" style={{ display: "grid", gap: "0.45rem" }}>
          <strong>业务域工程交付报表（近 30 天）</strong>
          {analytics.by_domain.map((bd) => (
            <div key={bd.domain_name} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.82rem", padding: "0.35rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span><strong>{bd.domain_name}</strong> · {bd.project_count} 个项目</span>
              <span style={{ color: "var(--text-muted)" }}>
                运行 {bd.total_runs} (成功 {bd.succeeded_runs}) · MR 合并 {bd.merged_mrs} · P50 {(bd.p50_cycle_ms / 1000).toFixed(1)}s · ${bd.total_cost_usd.toFixed(3)}
              </span>
            </div>
          ))}
        </section>
      )}

      <section className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
        <strong>{dict.createProject}</strong>
        <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
          <input className="zf-input" style={{ maxWidth: 200 }} placeholder="项目标识 slug (e.g. demo)" value={slug} onChange={(e) => setSlug(e.target.value)} />
          <input className="zf-input" style={{ maxWidth: 280 }} placeholder="项目名称" value={name} onChange={(e) => setName(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={handleCreateProject}>{dict.createProject}</button>
        </div>
        {msg && <div style={{ color: "var(--accent-amber)", fontSize: "0.85rem" }}>{msg}</div>}
      </section>

      {metrics.length > 0 && (
        <section className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
          <strong>工作流效能排行（近 30 天）</strong>
          <div style={{ display: "grid", gap: "0.35rem" }}>
            {metrics.map((m) => (
              <div key={m.workflow_id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.83rem", padding: "0.35rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                <span><strong>{m.workflow_name}</strong> ({m.workflow_key})</span>
                <span style={{ color: "var(--text-muted)" }}>
                  总 {m.total_runs} / 成功 {m.succeeded_runs} / 失败 {m.failed_runs} · 均耗时 {(m.avg_duration_ms / 1000).toFixed(1)}s · ${m.total_cost_usd.toFixed(3)}
                </span>
              </div>
            ))}
          </div>
        </section>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
        <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <strong>通用 SOP 蓝图库</strong>
          {blueprints.map((bp) => (
            <div key={bp.id} style={{ padding: "0.65rem", borderRadius: "var(--radius-md)", border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: "0.75rem" }}>
              <div>
                <div style={{ fontWeight: 600 }}>{bp.name}</div>
                <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>{bp.key} · {bp.description}</div>
              </div>
              <button className="zf-btn" onClick={() => handleCloneBlueprint(bp.id)}>{dict.cloneExtends}</button>
            </div>
          ))}
        </section>

        <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <strong>近期 Run 执行记录</strong>
          {runs.slice(0, 8).map((r) => (
            <div key={r.id} style={{ padding: "0.65rem", borderRadius: "var(--radius-md)", border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <div>
                <div style={{ fontWeight: 600 }}>{r.workflow_snapshot?.workflow?.name || r.workflow_id}</div>
                <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>#{r.id.slice(0, 8)} · {r.created_at.slice(0, 19)}</div>
              </div>
              <div style={{ display: "flex", alignItems: "center", gap: "0.5rem" }}>
                <span className="zf-badge">{r.status}</span>
                <button className="zf-btn" onClick={() => onOpenRun(r.id)}>查看</button>
              </div>
            </div>
          ))}
        </section>
      </div>
    </div>
  );
}
