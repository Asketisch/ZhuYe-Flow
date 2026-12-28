import { useMemo, useState } from "react";
import type { I18nDict } from "../../i18n/translations";
import type { AgentTraceItem } from "../../types/flowExt";
import { buildTraceWaterfall, formatSpanDuration, type WaterfallSpan } from "./traceWaterfallModel";
import "./traceWaterfall.css";

interface Props {
  dict: I18nDict;
  items: AgentTraceItem[];
  onInspectRaw?: (seq: number) => void;
}

/** 节点内 Agent Span 时间轴瀑布视图：展示嵌套层级、未追踪间隙、Slowest 瓶颈与内联详情。 */
export function TraceWaterfallView({ dict, items, onInspectRaw }: Props) {
  const model = useMemo(() => buildTraceWaterfall(items), [items]);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  const selected: WaterfallSpan | null = useMemo(
    () => model.spans.find((s) => s.id === selectedId) ?? null,
    [model.spans, selectedId],
  );

  if (model.spans.length === 0) {
    return (
      <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", padding: "0.75rem 0" }}>
        {dict.traceEmptyHint}
      </div>
    );
  }

  const total = Math.max(1, model.totalDurationMs);
  const ticks = [0, 0.25, 0.5, 0.75, 1];

  return (
    <div className="zf-wf-shell">
      <div className="zf-wf-summary">
        <div style={{ display: "flex", gap: "0.65rem", flexWrap: "wrap", alignItems: "center" }}>
          <span>
            {model.spans.length} {dict.traceWaterfallSpans}
          </span>
          <span>
            {dict.traceWaterfallTotal}: <strong>{formatSpanDuration(total)}</strong>
          </span>
          {model.gaps.length > 0 && (
            <span className="zf-badge" style={{ fontSize: "0.68rem" }}>
              {dict.traceWaterfallGaps}: {model.gaps.length}
            </span>
          )}
          {(model.totalTokensIn + model.totalTokensOut) > 0 && (
            <span>
              {(model.totalTokensIn + model.totalTokensOut).toLocaleString()} tok
            </span>
          )}
          {model.totalCostUsd > 0 && <span>${model.totalCostUsd.toFixed(4)}</span>}
        </div>
        <span style={{ fontSize: "0.69rem" }}>{dict.traceWaterfallGapLegend}</span>
      </div>

      <div className="zf-wf-grid" role="region" aria-label={dict.traceViewWaterfall}>
        <div className="zf-wf-axis-row">
          <span>SPAN</span>
          <div className="zf-wf-axis-track">
            {ticks.map((t) => (
              <span key={t}>{formatSpanDuration(total * t)}</span>
            ))}
          </div>
          <span style={{ textAlign: "right" }}>{dict.swimlaneRuntime}</span>
        </div>

        <div className="zf-wf-rows">
          {model.spans.map((sp) => {
            const leftPct = Math.min(99, (sp.startMs / total) * 100);
            const widthPct = Math.max(1.2, Math.min(100 - leftPct, (sp.durationMs / total) * 100));
            const barClass = [
              "zf-wf-bar",
              sp.isRunning
                ? "is-running"
                : sp.hasError
                  ? "is-error"
                  : sp.kind === "gate"
                    ? "is-gate"
                    : sp.isSlowest
                      ? "is-slowest"
                      : "",
              sp.estimated ? "is-estimated" : "",
            ]
              .filter(Boolean)
              .join(" ");

            return (
              <button
                key={sp.id}
                type="button"
                className={`zf-wf-row ${selectedId === sp.id ? "is-selected" : ""}`}
                onClick={() => setSelectedId(selectedId === sp.id ? null : sp.id)}
                aria-expanded={selectedId === sp.id}
              >
                <span className="zf-wf-label" style={{ paddingLeft: sp.depth * 12 }}>
                  <span style={{ color: "var(--text-muted)", fontFamily: "var(--font-mono)", fontSize: "0.65rem", flexShrink: 0 }}>
                    {sp.kind === "tool_call" ? "TOOL" : sp.kind.slice(0, 5).toUpperCase()}
                  </span>
                  <span className="zf-wf-title" title={sp.title}>
                    {sp.title}
                  </span>
                </span>

                <div className="zf-wf-track">
                  {model.gaps.map((g) => (
                    <div
                      key={g.id}
                      className="zf-wf-gap"
                      title={`${dict.traceWaterfallGapLegend}: ${formatSpanDuration(g.durationMs)}`}
                      style={{
                        left: `${(g.startMs / total) * 100}%`,
                        width: `${Math.max(0.8, (g.durationMs / total) * 100)}%`,
                      }}
                    />
                  ))}
                  <div
                    className={barClass}
                    style={{ left: `${leftPct}%`, width: `${widthPct}%` }}
                    title={`${sp.title} · ${formatSpanDuration(sp.durationMs)}${sp.estimated ? " (~)" : ""}`}
                  />
                </div>

                <span className="zf-wf-dur">
                  {sp.isSlowest && (
                    <span
                      style={{
                        marginRight: 4,
                        fontSize: "0.62rem",
                        color: "var(--status-warning)",
                        fontWeight: 700,
                      }}
                    >
                      {dict.traceSlowestBadge}
                    </span>
                  )}
                  {sp.estimated ? "~" : ""}
                  {formatSpanDuration(sp.durationMs)}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      {selected && (
        <div className="zf-wf-inspector">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <strong>{selected.title}</strong>
              <span className="zf-badge" style={{ fontSize: "0.66rem" }}>{selected.kind}</span>
              {selected.isSlowest && (
                <span className="zf-badge" style={{ fontSize: "0.66rem", color: "var(--status-warning)", borderColor: "var(--status-warning)" }}>
                  {dict.traceSlowestBadge}
                </span>
              )}
              {selected.exitCode !== null && (
                <span
                  className="zf-badge"
                  style={{
                    fontSize: "0.66rem",
                    color: selected.exitCode === 0 ? "var(--status-success)" : "var(--status-danger)",
                    borderColor: selected.exitCode === 0 ? "var(--status-success)" : "var(--status-danger)",
                  }}
                >
                  exit={selected.exitCode}
                </span>
              )}
            </div>
            <div style={{ display: "flex", gap: 6 }}>
              {onInspectRaw && (
                <button
                  type="button"
                  className="zf-btn"
                  style={{ fontSize: "0.7rem", padding: "0.16rem 0.45rem" }}
                  onClick={() => onInspectRaw(selected.seq)}
                >
                  {dict.traceOpenInList}
                </button>
              )}
              <button
                type="button"
                className="zf-btn"
                style={{ fontSize: "0.7rem", padding: "0.16rem 0.45rem" }}
                onClick={() => setSelectedId(null)}
              >
                {dict.close}
              </button>
            </div>
          </div>

          <div style={{ display: "flex", gap: "0.9rem", flexWrap: "wrap", color: "var(--text-muted)", fontFamily: "var(--font-mono)", fontSize: "0.71rem" }}>
            <span>+{formatSpanDuration(selected.startMs)} → +{formatSpanDuration(selected.endMs)}</span>
            <span>{dict.swimlaneRuntime}: {selected.estimated ? "~" : ""}{formatSpanDuration(selected.durationMs)}</span>
            {(selected.tokensIn > 0 || selected.tokensOut > 0) && (
              <span>Tokens: {selected.tokensIn.toLocaleString()} in / {selected.tokensOut.toLocaleString()} out</span>
            )}
            {selected.costUsd > 0 && <span>Cost: ${selected.costUsd.toFixed(4)}</span>}
          </div>

          {selected.detail && (
            <pre style={{ margin: 0, whiteSpace: "pre-wrap", wordBreak: "break-word", fontFamily: "var(--font-mono)", fontSize: "0.72rem", background: "var(--bg-canvas)", padding: "0.45rem 0.55rem", borderRadius: "var(--radius-sm)", maxHeight: 180, overflowY: "auto" }}>
              {selected.detail}
            </pre>
          )}

          {Object.keys(selected.payload).length > 0 && (
            <details>
              <summary style={{ cursor: "pointer", color: "var(--text-muted)", fontSize: "0.72rem" }}>
                Payload JSON
              </summary>
              <pre style={{ margin: "0.35rem 0 0", fontFamily: "var(--font-mono)", fontSize: "0.7rem", background: "var(--bg-canvas)", padding: "0.45rem 0.55rem", borderRadius: "var(--radius-sm)", overflowX: "auto", maxHeight: 180 }}>
                {JSON.stringify(selected.payload, null, 2)}
              </pre>
            </details>
          )}
        </div>
      )}
    </div>
  );
}
