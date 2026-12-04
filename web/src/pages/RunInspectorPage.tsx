import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { FlowCanvas } from "../components/FlowCanvas";
import type { I18nDict } from "../i18n/translations";
import type {
  ApprovalRecord,
  ArtifactRecord,
  NodeRunRecord,
  RunEventRecord,
  RunRecord,
} from "../types/flow";

interface Props {
  dict: I18nDict;
  runs: RunRecord[];
  selectedRunId: string | null;
  onSelectRun: (runId: string) => void;
  onRefresh: () => void;
}

export function RunInspectorPage({ dict, runs, selectedRunId, onSelectRun, onRefresh }: Props) {
  const [run, setRun] = useState<RunRecord | null>(null);
  const [nodeRuns, setNodeRuns] = useState<NodeRunRecord[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [events, setEvents] = useState<RunEventRecord[]>([]);
  const [filterNode, setFilterNode] = useState<string | null>(null);
  const [categoryFilter, setCategoryFilter] = useState<string>("all");
  const [activeTab, setActiveTab] = useState<"events" | "artifacts">("events");
  const [msg, setMsg] = useState<string | null>(null);

  useEffect(() => {
    if (!selectedRunId && runs.length > 0) {
      onSelectRun(runs[0].id);
    }
  }, [selectedRunId, runs, onSelectRun]);

  async function loadDetail(id: string) {
    try {
      const d = await flowApi.getRunDetail(id);
      setRun(d.run);
      setNodeRuns(d.node_runs);
      setArtifacts(d.artifacts);
      setApprovals(d.approvals);
      const ev = await flowApi.listEvents(id, 0);
      setEvents(ev.items);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    if (!selectedRunId) return;
    void loadDetail(selectedRunId);

    const es = new EventSource(flowApi.eventStreamUrl(selectedRunId));
    es.onmessage = (ev) => {
      try {
        const parsed = JSON.parse(ev.data) as RunEventRecord;
        setEvents((prev) =>
          prev.some((p) => p.seq === parsed.seq) ? prev : [...prev, parsed],
        );
        void flowApi.getRunDetail(selectedRunId).then((d) => {
          setRun(d.run);
          setNodeRuns(d.node_runs);
          setArtifacts(d.artifacts);
          setApprovals(d.approvals);
        });
      } catch {
        // 忽略保活心跳或非 JSON 事件
      }
    };
    const timer = setInterval(() => void loadDetail(selectedRunId), 3000);
    return () => {
      es.close();
      clearInterval(timer);
    };
  }, [selectedRunId]);

  const liveStatuses: Record<string, string> = {};
  for (const nr of nodeRuns) {
    liveStatuses[nr.node_id] = nr.status;
  }

  const filteredEvents = events.filter((e) => {
    if (filterNode && e.node_id !== filterNode) return false;
    if (categoryFilter !== "all" && e.category !== categoryFilter) return false;
    return true;
  });

  async function control(action: "pause" | "resume" | "cancel" | "rerun") {
    if (!run) return;
    try {
      await flowApi.controlRun(run.id, action);
      setMsg(`已发送 ${action} 指令`);
      onRefresh();
      await loadDetail(run.id);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.6rem", alignItems: "center" }}>
        <div style={{ display: "flex", gap: "0.6rem", alignItems: "center" }}>
          <select
            className="zf-select"
            style={{ width: 290 }}
            value={selectedRunId || ""}
            onChange={(e) => onSelectRun(e.target.value)}
          >
            {runs.map((r) => (
              <option key={r.id} value={r.id}>
                [{r.status}] {r.workflow_snapshot?.workflow?.name || r.id.slice(0, 8)} · #{r.id.slice(0, 8)}
              </option>
            ))}
          </select>
          {run && (
            <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>
              {run.status} · Tokens {(run.usage_totals?.input_tokens ?? 0) + (run.usage_totals?.output_tokens ?? 0)}
            </span>
          )}
        </div>
        {run && (
          <div style={{ display: "flex", gap: "0.45rem" }}>
            <button className="zf-btn" onClick={() => control("pause")}>{dict.pause}</button>
            <button className="zf-btn" onClick={() => control("resume")}>{dict.resume}</button>
            <button className="zf-btn zf-btn-danger" onClick={() => control("cancel")}>{dict.cancel}</button>
            <button className="zf-btn zf-btn-primary" onClick={() => control("rerun")}>{dict.rerun}</button>
          </div>
        )}
      </div>

      {msg && <div className="zf-card" style={{ fontSize: "0.84rem", color: "var(--accent-amber)" }}>{msg}</div>}

      {approvals.some((a) => a.status === "pending") && (
        <div className="zf-card" style={{ borderColor: "var(--status-warning)", color: "var(--status-warning)" }}>
          存在待人工审批关口（请切换到顶部「{dict.navApprovals}」页进行 Approve / Guide / Reject 裁决）。
        </div>
      )}

      {run?.workflow_snapshot?.workflow && (
        <FlowCanvas
          ir={run.workflow_snapshot.workflow}
          liveStatuses={liveStatuses}
          height={360}
          selectedNodeId={filterNode}
          onSelectNode={setFilterNode}
        />
      )}

      <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.5rem", alignItems: "center" }}>
          <div style={{ display: "flex", gap: "0.45rem" }}>
            <button className={`zf-btn ${activeTab === "events" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("events")}>
              实时 SSE 事件流 ({filteredEvents.length})
            </button>
            <button className={`zf-btn ${activeTab === "artifacts" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("artifacts")}>
              交付产物 ({artifacts.length})
            </button>
          </div>

          {activeTab === "events" && (
            <div style={{ display: "flex", gap: "0.4rem", alignItems: "center" }}>
              {["all", "lifecycle", "model", "tool", "usage", "control", "log"].map((cat) => (
                <button
                  key={cat}
                  className={`zf-btn ${categoryFilter === cat ? "zf-btn-primary" : ""}`}
                  style={{ padding: "0.25rem 0.6rem", fontSize: "0.76rem" }}
                  onClick={() => setCategoryFilter(cat)}
                >
                  {cat}
                </button>
              ))}
              {filterNode && (
                <button className="zf-btn" onClick={() => setFilterNode(null)}>
                  清除节点过滤 ({filterNode})
                </button>
              )}
            </div>
          )}
        </div>

        {activeTab === "events" ? (
          <div style={{ maxHeight: 340, overflowY: "auto", display: "grid", gap: "0.4rem" }}>
            {filteredEvents.map((ev) => (
              <div
                key={ev.seq}
                style={{
                  padding: "0.45rem 0.65rem",
                  background: "var(--bg-canvas)",
                  border: "1px solid var(--border-subtle)",
                  borderRadius: "var(--radius-sm)",
                  fontFamily: "ui-monospace, SFMono-Regular, monospace",
                  fontSize: "0.78rem",
                }}
              >
                <span style={{ color: "var(--accent-amber)" }}>#{ev.seq} [{ev.category}]</span>{" "}
                <strong>{ev.event_type}</strong>
                {ev.node_id ? ` (${ev.node_id})` : ""} —{" "}
                <span style={{ color: "var(--text-muted)" }}>{JSON.stringify(ev.payload)}</span>
              </div>
            ))}
          </div>
        ) : (
          <div style={{ display: "grid", gap: "0.5rem" }}>
            {artifacts.map((art) => (
              <div
                key={art.id}
                style={{
                  padding: "0.65rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  opacity: art.is_stale ? 0.65 : 1,
                }}
              >
                <div>
                  <div style={{ fontWeight: 600 }}>
                    {art.name} · {art.relative_path}
                    {art.is_stale && (
                      <span className="zf-badge" style={{ marginLeft: 8, color: "var(--status-warning)" }}>
                        {dict.staleArtifact}
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>
                    节点 {art.node_id} · attempt #{art.attempt} · {art.size_bytes} bytes
                  </div>
                </div>
                <a
                  className="zf-btn"
                  href={flowApi.artifactDownloadUrl(art.id)}
                  target="_blank"
                  rel="noreferrer"
                >
                  下载 / 查看
                </a>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
