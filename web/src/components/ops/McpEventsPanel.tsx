import { useEffect, useMemo, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type { McpGatewayEventItem } from "../../types/flowExt";
import { IconRefresh } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  dict: I18nDict;
}

/** MCP 网关调用审计事件观测面板（支持按结果过滤与手动刷新）。 */
export function McpEventsPanel({ dict }: Props) {
  const ui = useUiFeedback();
  const [events, setEvents] = useState<McpGatewayEventItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [outcomeFilter, setOutcomeFilter] = useState("");

  async function load() {
    setLoading(true);
    try {
      const res = await flowExtApi.listMcpEvents(200);
      setEvents(res.items || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  const filtered = useMemo(
    () => (outcomeFilter ? events.filter((e) => e.outcome === outcomeFilter) : events),
    [events, outcomeFilter],
  );

  const outcomeOptions = useMemo(
    () => Array.from(new Set(events.map((e) => e.outcome))).sort(),
    [events],
  );

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <strong>{dict.mcpEventsTitle} ({filtered.length})</strong>
        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          <select
            className="zf-select"
            style={{ width: 140, fontSize: "0.78rem" }}
            value={outcomeFilter}
            onChange={(e) => setOutcomeFilter(e.target.value)}
          >
            <option value="">{dict.mcpEventsFilterAll}</option>
            {outcomeOptions.map((o) => (
              <option key={o} value={o}>{o}</option>
            ))}
          </select>
          <button className="zf-btn" disabled={loading} onClick={() => void load()}>
            <IconRefresh size={13} /> {loading ? dict.loading : dict.refresh}
          </button>
        </div>
      </div>

      {filtered.length === 0 ? (
        <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", padding: "0.5rem 0" }}>
          {dict.mcpEventsEmpty}
        </div>
      ) : (
        <div style={{ overflowX: "auto" }}>
          <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "0.8rem" }}>
            <thead>
              <tr style={{ textAlign: "left", borderBottom: "1px solid var(--border-subtle)", color: "var(--text-muted)" }}>
                <th style={{ padding: "0.4rem 0.5rem" }}>{dict.mcpTimeLabel}</th>
                <th style={{ padding: "0.4rem 0.5rem" }}>{dict.mcpToolLabel}</th>
                <th style={{ padding: "0.4rem 0.5rem" }}>{dict.mcpOutcomeLabel}</th>
                <th style={{ padding: "0.4rem 0.5rem" }}>{dict.mcpRequestIdLabel}</th>
                <th style={{ padding: "0.4rem 0.5rem" }}>{dict.mcpDetailLabel}</th>
              </tr>
            </thead>
            <tbody>
              {filtered.map((ev) => {
                const isBad = ev.outcome === "denied" || ev.outcome === "error" || ev.outcome === "rate_limited";
                return (
                  <tr key={ev.id} style={{ borderBottom: "1px solid var(--border-subtle)" }}>
                    <td style={{ padding: "0.4rem 0.5rem", whiteSpace: "nowrap", color: "var(--text-muted)" }}>
                      {new Date(ev.created_at).toLocaleString()}
                    </td>
                    <td style={{ padding: "0.4rem 0.5rem", whiteSpace: "nowrap" }}>
                      <code style={{ fontFamily: "var(--font-mono)" }}>{ev.tool_name}</code>{" "}
                      <span
                        className="zf-badge"
                        style={ev.is_write ? { color: "var(--status-warning)", borderColor: "var(--status-warning)" } : undefined}
                      >
                        {ev.is_write ? dict.mcpWriteTag : dict.mcpReadTag}
                      </span>
                    </td>
                    <td style={{ padding: "0.4rem 0.5rem" }}>
                      <span
                        className="zf-badge"
                        style={isBad ? { color: "var(--status-failed)", borderColor: "var(--status-failed)" } : undefined}
                      >
                        {ev.outcome}
                      </span>
                    </td>
                    <td style={{ padding: "0.4rem 0.5rem", fontFamily: "var(--font-mono)", fontSize: "0.74rem", color: "var(--text-muted)" }}>
                      {ev.request_id || "—"}
                    </td>
                    <td style={{ padding: "0.4rem 0.5rem", color: "var(--text-muted)" }}>
                      {ev.detail || "—"}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
