import { useState } from "react";
import type { I18nDict } from "../../i18n/translations";
import type { AgentTraceItem } from "../../types/flowExt";
import { RichMarkdown } from "../ui/RichMarkdown";
import { TraceWaterfallView } from "./TraceWaterfallView";

interface Props {
  dict: I18nDict;
  items: AgentTraceItem[];
}

const KIND_STYLE: Record<string, { label: string; color: string }> = {
  thinking: { label: "THINKING", color: "var(--text-muted)" },
  message: { label: "ASSISTANT", color: "var(--text-primary)" },
  tool_call: { label: "TOOL CALL", color: "var(--text-secondary)" },
  tool_result: { label: "TOOL RESULT", color: "var(--status-success)" },
  command: { label: "COMMAND", color: "var(--text-primary)" },
  gate: { label: "GATE", color: "var(--status-warning)" },
  artifact: { label: "ARTIFACT", color: "var(--text-secondary)" },
  diff: { label: "DIFF", color: "var(--text-secondary)" },
  steer: { label: "STEER", color: "var(--text-primary)" },
  manager: { label: "MANAGER", color: "var(--text-primary)" },
  error: { label: "ERROR", color: "var(--status-danger)" },
  phase: { label: "PHASE", color: "var(--text-muted)" },
};

function fmtTime(iso: string): string {
  try {
    return new Date(iso).toLocaleTimeString([], { hour12: false });
  } catch {
    return iso;
  }
}

export function AgentTraceTimeline({ dict, items }: Props) {
  const [expanded, setExpanded] = useState<Record<number, boolean>>({});
  const [kindFilter, setKindFilter] = useState<string>("all");
  const [viewMode, setViewMode] = useState<"list" | "waterfall">("list");

  const visible = kindFilter === "all" ? items : items.filter((it) => it.kind === kindFilter);

  const toggle = (seq: number) =>
    setExpanded((prev) => ({ ...prev, [seq]: !prev[seq] }));

  if (items.length === 0) {
    return (
      <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", padding: "0.75rem 0" }}>
        {dict.traceEmptyHint}
      </div>
    );
  }

  return (
    <div style={{ display: "grid", gap: "0.55rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", gap: "0.45rem", flexWrap: "wrap", alignItems: "center" }}>
        <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap", alignItems: "center" }}>
          {["all", "thinking", "message", "tool_call", "command", "gate", "error", "steer"].map((k) => (
            <button
              key={k}
              className={`zf-btn ${kindFilter === k ? "zf-btn-primary" : ""}`}
              style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }}
              onClick={() => setKindFilter(k)}
            >
              {k === "all" ? `ALL (${items.length})` : k}
            </button>
          ))}
        </div>
        <div style={{ display: "flex", gap: "0.25rem" }}>
          <button
            type="button"
            className={`zf-btn ${viewMode === "list" ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.18rem 0.52rem", fontSize: "0.72rem" }}
            onClick={() => setViewMode("list")}
          >
            {dict.traceViewList}
          </button>
          <button
            type="button"
            className={`zf-btn ${viewMode === "waterfall" ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.18rem 0.52rem", fontSize: "0.72rem" }}
            onClick={() => setViewMode("waterfall")}
          >
            {dict.traceViewWaterfall}
          </button>
        </div>
      </div>

      {viewMode === "waterfall" ? (
        <TraceWaterfallView
          dict={dict}
          items={visible}
          onInspectRaw={(seq) => {
            setExpanded((prev) => ({ ...prev, [seq]: true }));
            setViewMode("list");
          }}
        />
      ) : (
      <div style={{ display: "grid", gap: "0.4rem", maxHeight: 520, overflowY: "auto", paddingRight: 2 }}>
        {visible.map((it) => {
          const st = KIND_STYLE[it.kind] ?? { label: it.kind.toUpperCase(), color: "var(--text-muted)" };
          const isOpen = !!expanded[it.seq] || it.kind === "message" || it.kind === "error" || it.kind === "gate";
          const findings =
            it.kind === "gate" && Array.isArray(it.payload?.findings)
              ? (it.payload.findings as Array<{
                  severity?: string | null;
                  title?: string;
                  evidence?: string | null;
                  code?: string;
                  message?: string;
                  file?: string;
                  line?: number;
                }>)
              : [];
          const stdout = typeof it.payload?.stdout === "string" ? it.payload.stdout : null;
          const stderr = typeof it.payload?.stderr === "string" ? it.payload.stderr : null;
          const exitCode = typeof it.payload?.exit_code === "number" ? it.payload.exit_code : null;
          const durMs = typeof it.payload?.duration_ms === "number" ? it.payload.duration_ms : null;

          return (
            <div
              key={it.seq}
              style={{
                border: "1px solid var(--border-subtle)",
                borderLeft: `3px solid ${st.color}`,
                borderRadius: "var(--radius-sm)",
                background: "var(--bg-subtle)",
                padding: "0.45rem 0.6rem",
                display: "grid",
                gap: "0.3rem",
              }}
            >
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 8,
                  cursor: "pointer",
                  fontSize: "0.76rem",
                }}
                onClick={() => toggle(it.seq)}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", minWidth: 0 }}>
                  <span style={{ color: st.color, fontWeight: 700, fontFamily: "var(--font-mono)", fontSize: "0.69rem" }}>
                    {st.label}
                  </span>
                  {it.attempt != null && (
                    <span className="zf-badge" style={{ fontSize: "0.66rem" }}>#{it.attempt}</span>
                  )}
                  {it.stream && (
                    <span className="zf-badge" style={{ fontSize: "0.66rem" }}>{it.stream}</span>
                  )}
                  {it.truncated && (
                    <span className="zf-badge" style={{ fontSize: "0.66rem", color: "var(--status-warning)", borderColor: "var(--status-warning)" }}>
                      {dict.nodeTruncatedBadge}
                    </span>
                  )}
                  <span style={{ fontWeight: 500, wordBreak: "break-word" }}>{it.title}</span>
                  {exitCode !== null && (
                    <span
                      className="zf-badge"
                      style={{
                        fontSize: "0.66rem",
                        color: exitCode === 0 ? "var(--status-success)" : "var(--status-danger)",
                        borderColor: exitCode === 0 ? "var(--status-success)" : "var(--status-danger)",
                      }}
                    >
                      exit={exitCode}
                    </span>
                  )}
                  {durMs !== null && (
                    <span style={{ color: "var(--text-muted)", fontSize: "0.7rem" }}>{durMs}ms</span>
                  )}
                </div>
                <span style={{ color: "var(--text-muted)", fontFamily: "var(--font-mono)", fontSize: "0.69rem", flexShrink: 0 }}>
                  {fmtTime(it.created_at)}
                </span>
              </div>

              {isOpen && (
                <div style={{ display: "grid", gap: "0.3rem", fontSize: "0.78rem" }}>
                  {it.kind === "message" && it.detail ? (
                    <RichMarkdown text={it.detail} />
                  ) : it.detail ? (
                    <pre
                      style={{
                        margin: 0,
                        whiteSpace: "pre-wrap",
                        wordBreak: "break-word",
                        fontFamily: "var(--font-mono)",
                        fontSize: "0.74rem",
                        background: "var(--bg-canvas)",
                        padding: "0.4rem 0.5rem",
                        borderRadius: "var(--radius-sm)",
                        maxHeight: 260,
                        overflowY: "auto",
                      }}
                    >
                      {it.detail}
                    </pre>
                  ) : null}

                  {stdout && (
                    <pre
                      style={{
                        margin: 0,
                        whiteSpace: "pre-wrap",
                        fontFamily: "var(--font-mono)",
                        fontSize: "0.72rem",
                        background: "var(--bg-canvas)",
                        padding: "0.35rem 0.5rem",
                        borderRadius: "var(--radius-sm)",
                        maxHeight: 220,
                        overflowY: "auto",
                      }}
                    >
                      {stdout}
                    </pre>
                  )}
                  {stderr && (
                    <pre
                      style={{
                        margin: 0,
                        whiteSpace: "pre-wrap",
                        fontFamily: "var(--font-mono)",
                        fontSize: "0.72rem",
                        color: "var(--status-danger)",
                        background: "var(--status-danger-soft)",
                        padding: "0.35rem 0.5rem",
                        borderRadius: "var(--radius-sm)",
                        maxHeight: 200,
                        overflowY: "auto",
                      }}
                    >
                      {stderr}
                    </pre>
                  )}

                  {findings.length > 0 && (
                    <div style={{ display: "grid", gap: 4 }}>
                      {findings.map((f, idx) => (
                        <div
                          key={idx}
                          style={{
                            fontSize: "0.73rem",
                            padding: "0.25rem 0.45rem",
                            borderRadius: 4,
                            background: "var(--status-danger-soft)",
                            color: "var(--status-danger)",
                          }}
                        >
                          <strong>[{f.severity ?? "error"}{f.code ? `:${f.code}` : ""}]</strong>{" "}
                          {f.title || f.message || "-"}
                          {f.evidence ? <span style={{ color: "var(--text-muted)" }}> — {f.evidence}</span> : null}
                          {f.file ? <span style={{ color: "var(--text-muted)" }}> ({f.file}{f.line ? `:${f.line}` : ""})</span> : null}
                        </div>
                      ))}
                    </div>
                  )}

                  {expanded[it.seq] && Object.keys(it.payload ?? {}).length > 0 && (
                    <pre
                      style={{
                        margin: 0,
                        fontFamily: "var(--font-mono)",
                        fontSize: "0.7rem",
                        color: "var(--text-muted)",
                        background: "var(--bg-canvas)",
                        padding: "0.35rem 0.5rem",
                        borderRadius: "var(--radius-sm)",
                        overflowX: "auto",
                      }}
                    >
                      {JSON.stringify(it.payload, null, 2)}
                    </pre>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
      )}
    </div>
  );
}
