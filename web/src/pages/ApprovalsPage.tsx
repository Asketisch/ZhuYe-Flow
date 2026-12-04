import { useState } from "react";
import { flowApi } from "../api/client";
import type { I18nDict } from "../i18n/translations";
import type { ApprovalRecord } from "../types/flow";

interface Props {
  dict: I18nDict;
  approvals: ApprovalRecord[];
  onRefresh: () => void;
  onOpenRun: (runId: string) => void;
}

export function ApprovalsPage({ dict, approvals, onRefresh, onOpenRun }: Props) {
  const [feedbackMap, setFeedbackMap] = useState<Record<string, string>>({});
  const [rejectMap, setRejectMap] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  async function decide(
    app: ApprovalRecord,
    decision: "approve" | "guide" | "reject",
  ) {
    setError(null);
    setBusyId(app.id);
    try {
      await flowApi.decideApproval(app.id, {
        decision,
        feedback: feedbackMap[app.id] || undefined,
        reject_to: rejectMap[app.id] || app.reject_to || undefined,
        lock_version: app.lock_version,
      });
      onRefresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      onRefresh();
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <h2 style={{ margin: 0 }}>{dict.navApprovals}</h2>
        <button className="zf-btn" onClick={onRefresh}>
          刷新列表
        </button>
      </div>
      {error && (
        <div className="zf-card" style={{ borderColor: "var(--status-danger)", color: "var(--status-danger)" }}>
          {error}
        </div>
      )}
      {approvals.length === 0 ? (
        <div className="zf-card" style={{ color: "var(--text-muted)" }}>
          {dict.noApprovals}
        </div>
      ) : (
        approvals.map((app) => (
          <div key={app.id} className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <div>
                <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>
                  节点 {app.node_id}
                </span>
                <span style={{ marginLeft: 8, fontSize: "0.8rem", color: "var(--text-muted)" }}>
                  lock_v{app.lock_version}
                </span>
              </div>
              <button className="zf-btn" onClick={() => onOpenRun(app.run_id)}>
                查看 Run 详情
              </button>
            </div>
            <div style={{ padding: "0.75rem", background: "var(--bg-canvas)", borderRadius: "var(--radius-md)", whiteSpace: "pre-wrap" }}>
              {app.prompt}
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "2fr 1fr", gap: "0.65rem" }}>
              <input
                className="zf-input"
                placeholder="审批意见 / Guide 补充要求 / Reject 返工说明"
                value={feedbackMap[app.id] || ""}
                onChange={(e) => setFeedbackMap((m) => ({ ...m, [app.id]: e.target.value }))}
              />
              <input
                className="zf-input"
                placeholder={`打回节点 (${app.reject_to || "默认上游"})`}
                value={rejectMap[app.id] ?? app.reject_to ?? ""}
                onChange={(e) => setRejectMap((m) => ({ ...m, [app.id]: e.target.value }))}
              />
            </div>
            <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
              <button
                className="zf-btn zf-btn-primary"
                disabled={busyId === app.id}
                onClick={() => decide(app, "approve")}
              >
                {dict.approve}
              </button>
              <button
                className="zf-btn"
                disabled={busyId === app.id}
                onClick={() => decide(app, "guide")}
              >
                {dict.guide}
              </button>
              <button
                className="zf-btn zf-btn-danger"
                disabled={busyId === app.id}
                onClick={() => decide(app, "reject")}
              >
                {dict.reject}
              </button>
            </div>
          </div>
        ))
      )}
    </div>
  );
}
