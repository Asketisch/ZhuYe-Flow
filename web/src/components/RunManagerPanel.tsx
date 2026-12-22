import { useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type { I18nDict } from "../i18n/translations";
import type { RunManagerOverview } from "../types/flowExt";
import { RichMarkdown } from "./ui/RichMarkdown";

interface Props {
  dict: I18nDict;
  runId: string;
  overview: RunManagerOverview | null;
  onSelectRun?: (runId: string) => void;
}

export function RunManagerPanel({ dict, runId, overview, onSelectRun }: Props) {
  const [statusFilter, setStatusFilter] = useState<"all" | "ok" | "failed">("all");
  const [expandedSeq, setExpandedSeq] = useState<number | null>(null);

  if (!overview || !overview.manager_spec?.enabled) {
    return (
      <div className="zf-card" style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
        {dict.managerDisabledHint}
      </div>
    );
  }

  const reports = overview.reports.filter((r) => statusFilter === "all" || r.status === statusFilter);
  const { summary, interventions } = overview;

  return (
    <div style={{ display: "grid", gap: "0.75rem" }}>
      {/* 顶部状态汇总卡 */}
      <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
          <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
            <strong>{dict.managerAgent}</strong>
            <span className="zf-badge" style={{ borderColor: summary.total_interventions > 0 ? "var(--accent-amber)" : "var(--status-success)" }}>
              {summary.total_interventions > 0
                ? `已激活 ${summary.total_interventions} 次（故障 ${summary.failure_interventions}）`
                : dict.managerStandby}
            </span>
            <span className="zf-badge">
              缓存汇报 {summary.total_reports}（正常 {summary.ok_reports} / 失败 {summary.failed_reports}）
            </span>
            {overview.manager_spec.harness && (
              <span className="zf-badge">{overview.manager_spec.harness}</span>
            )}
          </div>
          {overview.has_cache_file && (
            <a
              className="zf-btn"
              style={{ fontSize: "0.76rem", color: "inherit", textDecoration: "none" }}
              href={flowExtApi.downloadRunManagerReportCacheUrl(runId)}
              target="_blank"
              rel="noreferrer"
            >
              {dict.managerDownloadCache}
            </a>
          )}
        </div>

        {summary.final_summary && (
          <div style={{ padding: "0.6rem", borderRadius: 6, background: "var(--bg-subtle)" }}>
            <RichMarkdown text={summary.final_summary} />
          </div>
        )}

        {summary.next_steps && summary.next_steps.length > 0 && (
          <div style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
            <strong>{dict.managerNextSteps}</strong>
            <ul style={{ margin: 0, paddingLeft: "1.2rem" }}>
              {summary.next_steps.map((step, i) => (
                <li key={i}>{step}</li>
              ))}
            </ul>
          </div>
        )}

        {summary.triggered_run_id && (
          <div style={{ fontSize: "0.82rem", display: "flex", gap: 8, alignItems: "center" }}>
            <span>已自动触发下游 Run：</span>
            <button
              className="zf-btn"
              style={{ fontSize: "0.75rem" }}
              onClick={() => onSelectRun?.(summary.triggered_run_id!)}
            >
              {summary.triggered_run_id.slice(0, 8)} ↗
            </button>
          </div>
        )}
      </div>

      {/* 介入决策时间线 */}
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
        <strong style={{ fontSize: "0.86rem" }}>
          {dict.managerInterventions} ({interventions.length})
        </strong>
        {interventions.length === 0 ? (
          <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>
            {dict.managerStandby}
          </div>
        ) : (
          <div style={{ display: "grid", gap: 8 }}>
            {interventions.map((item) => (
              <div
                key={item.id}
                style={{
                  padding: "0.6rem",
                  borderRadius: 6,
                  border: "1px solid var(--border-subtle)",
                  display: "grid",
                  gap: 4,
                  fontSize: "0.8rem",
                }}
              >
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                  <span style={{ color: "var(--accent-amber)", fontWeight: 600 }}>#{item.seq}</span>
                  <span className="zf-badge">
                    {item.trigger_kind === "node_failed"
                      ? dict.managerTriggerFailed
                      : dict.managerTriggerCompleted}
                  </span>
                  {item.trigger_node_id && (
                    <span className="zf-badge">节点: {item.trigger_node_id}</span>
                  )}
                  <span className="zf-badge">{item.status}</span>
                  {item.decision_action && (
                    <span className="zf-badge" style={{ borderColor: "var(--accent-amber)" }}>
                      动作: {item.decision_action}
                    </span>
                  )}
                  <span style={{ color: "var(--text-muted)", fontSize: "0.74rem" }}>
                    传入缓存 {item.cached_report_count} 条 · {item.harness}
                  </span>
                </div>
                {item.decision_json && typeof item.decision_json.reason === "string" && (
                  <div>{item.decision_json.reason}</div>
                )}
                {item.summary && (
                  <div style={{ padding: "0.4rem", background: "var(--bg-subtle)", borderRadius: 4 }}>
                    <RichMarkdown text={item.summary} />
                  </div>
                )}
                {item.error && (
                  <div style={{ color: "var(--status-danger)" }}>{item.error}</div>
                )}
                {item.triggered_run_id && (
                  <button
                    className="zf-btn"
                    style={{ width: "fit-content", fontSize: "0.74rem" }}
                    onClick={() => onSelectRun?.(item.triggered_run_id!)}
                  >
                    查看下游 Run {item.triggered_run_id.slice(0, 8)} ↗
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {/* 节点双态汇报日志缓存 */}
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
          <strong style={{ fontSize: "0.86rem" }}>
            {dict.managerReportCache} ({reports.length})
          </strong>
          <div style={{ display: "flex", gap: 4 }}>
            {(["all", "ok", "failed"] as const).map((f) => (
              <button
                key={f}
                className={`zf-btn ${statusFilter === f ? "zf-btn-primary" : ""}`}
                style={{ padding: "0.2rem 0.55rem", fontSize: "0.74rem" }}
                onClick={() => setStatusFilter(f)}
              >
                {f === "all" ? "全部" : f === "ok" ? dict.managerStatusOk : dict.managerStatusFailed}
              </button>
            ))}
          </div>
        </div>
        {reports.length === 0 ? (
          <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>暂无缓存汇报</div>
        ) : (
          <div style={{ display: "grid", gap: 6 }}>
            {reports.map((r) => {
              const expanded = expandedSeq === r.seq;
              return (
                <div
                  key={r.seq}
                  style={{
                    border: "1px solid var(--border-subtle)",
                    borderRadius: 6,
                    padding: "0.45rem 0.6rem",
                    display: "grid",
                    gap: 4,
                    fontSize: "0.79rem",
                  }}
                >
                  <div
                    style={{ display: "flex", justifyContent: "space-between", alignItems: "center", cursor: "pointer", gap: 8, flexWrap: "wrap" }}
                    onClick={() => setExpandedSeq(expanded ? null : r.seq)}
                  >
                    <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                      <span style={{ color: "var(--text-muted)" }}>#{r.seq}</span>
                      <strong>{r.node_id}</strong>
                      <span className="zf-badge" style={{ borderColor: r.status === "ok" ? "var(--status-success)" : "var(--status-danger)" }}>
                        {r.status === "ok" ? dict.managerStatusOk : dict.managerStatusFailed}
                      </span>
                      <span className="zf-badge">{r.node_status}</span>
                      {r.handled_by && <span className="zf-badge">{r.handled_by}</span>}
                      <span style={{ color: "var(--text-muted)" }}>a{r.attempt} · {r.duration_ms}ms</span>
                    </div>
                    <span style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
                      {expanded ? "收起" : "展开日志"}
                    </span>
                  </div>
                  <div style={{ color: "var(--text-muted)" }}>{r.summary}</div>
                  {expanded && (
                    <div style={{ display: "grid", gap: 4, marginTop: 4 }}>
                      {r.error && (
                        <div style={{ color: "var(--status-danger)" }}>错误：{r.error}</div>
                      )}
                      {r.artifacts.length > 0 && (
                        <div style={{ fontSize: "0.75rem" }}>产物：{r.artifacts.join(", ")}</div>
                      )}
                      <pre
                        style={{
                          margin: 0,
                          padding: "0.5rem",
                          background: "var(--bg-subtle)",
                          borderRadius: 4,
                          maxHeight: 240,
                          overflow: "auto",
                          fontFamily: "var(--font-mono)",
                          fontSize: "0.73rem",
                          whiteSpace: "pre-wrap",
                        }}
                      >
                        {r.log_excerpt || "（无日志输出）"}
                      </pre>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
