import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { IconCheck, IconClock } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { ApprovalRecord, NodeSpec } from "../types/flow";

interface Props {
  dict: I18nDict;
  approvals: ApprovalRecord[];
  onRefresh: () => void;
  onOpenRun: (runId: string) => void;
}

function waitElapsedText(createdAt: string): { label: string; overdue: boolean } {
  const mins = Math.max(0, Math.floor((Date.now() - new Date(createdAt).getTime()) / 60000));
  if (mins < 60) return { label: `${mins}m`, overdue: false };
  const hours = Math.floor(mins / 60);
  return { label: `${hours}h ${mins % 60}m`, overdue: hours >= 1 };
}

export function ApprovalsPage({ dict, approvals, onRefresh, onOpenRun }: Props) {
  const ui = useUiFeedback();
  const [onlyPending, setOnlyPending] = useState(true);
  const [items, setItems] = useState<ApprovalRecord[]>(approvals);
  const [runNodesMap, setRunNodesMap] = useState<Record<string, NodeSpec[]>>({});
  const [feedbackMap, setFeedbackMap] = useState<Record<string, string>>({});
  const [rejectMap, setRejectMap] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);

  useEffect(() => {
    if (onlyPending) {
      setItems(approvals);
    } else {
      void flowApi
        .listApprovals(false)
        .then((r) => setItems(r.items))
        .catch((e) => ui.error(String(e)));
    }
  }, [onlyPending, approvals]);

  // 自动拉取关联 Run 的节点列表，提供精确的上游 reject_to 下拉选择
  useEffect(() => {
    const missingRunIds = Array.from(new Set(items.filter((a) => !runNodesMap[a.run_id]).map((a) => a.run_id)));
    missingRunIds.slice(0, 8).forEach((rid) => {
      void flowApi
        .getRunDetail(rid)
        .then((d) => {
          setRunNodesMap((prev) => ({
            ...prev,
            [rid]: d.run.workflow_snapshot.workflow.nodes || [],
          }));
        })
        .catch(() => {});
    });
  }, [items]);

  async function decide(app: ApprovalRecord, decision: "approve" | "guide" | "reject") {
    setBusyId(app.id);
    try {
      await flowApi.decideApproval(app.id, {
        decision,
        feedback: feedbackMap[app.id] || undefined,
        reject_to: rejectMap[app.id] || app.reject_to || undefined,
        lock_version: app.lock_version,
      });
      ui.success(`已提交 ${decision} 决策`);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
      onRefresh();
    } finally {
      setBusyId(null);
    }
  }

  async function handleBatchApprove() {
    const pending = items.filter((a) => a.status === "pending");
    if (pending.length === 0) return;
    const ok = await ui.confirm({
      title: "批量通过审批",
      message: `确定一次性 Approve 全部 ${pending.length} 条待处理审批？`,
    });
    if (!ok) return;
    try {
      await Promise.all(
        pending.map((a) =>
          flowApi.decideApproval(a.id, { decision: "approve", lock_version: a.lock_version }),
        ),
      );
      ui.success(`已批量通过 ${pending.length} 条审批`);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
      onRefresh();
    }
  }

  const overdueCount = items.filter((a) => a.status === "pending" && waitElapsedText(a.created_at).overdue).length;

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <h2 style={{ margin: 0, fontSize: "1.08rem" }}>{dict.navApprovals}</h2>
          <span className="zf-badge">{items.length} 条</span>
          {overdueCount > 0 && (
            <span className="zf-badge" style={{ borderColor: "var(--status-danger)", color: "var(--status-danger)" }}>
              超时待处理 {overdueCount}
            </span>
          )}
        </div>
        <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem" }}>
            <input
              type="checkbox"
              checked={!onlyPending}
              onChange={(e) => setOnlyPending(!e.target.checked)}
            />
            {dict.showHistory}
          </label>
          {onlyPending && items.length > 1 && (
            <button className="zf-btn zf-btn-primary" onClick={() => void handleBatchApprove()}>
              <IconCheck size={13} /> 批量全部通过 ({items.length})
            </button>
          )}
        </div>
      </div>

      {items.length === 0 ? (
        <div className="zf-card" style={{ color: "var(--text-muted)" }}>
          {dict.noApprovals}
        </div>
      ) : (
        items.map((app) => {
          const elapsed = waitElapsedText(app.created_at);
          const candidateNodes = (runNodesMap[app.run_id] || []).filter((n) => n.id !== app.node_id);
          const isPending = app.status === "pending";
          return (
            <div key={app.id} className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>节点 #{app.node_id}</span>
                  <span className="zf-badge">{app.status}</span>
                  <span className="zf-badge">lock v{app.lock_version}</span>
                  {isPending && (
                    <span
                      className="zf-badge"
                      style={{
                        color: elapsed.overdue ? "var(--status-danger)" : "var(--text-muted)",
                        borderColor: elapsed.overdue ? "var(--status-danger)" : undefined,
                      }}
                    >
                      <IconClock size={12} /> 已等待 {elapsed.label}
                    </span>
                  )}
                </div>
                <button className="zf-btn" onClick={() => onOpenRun(app.run_id)}>
                  查看 Run 产物与 Diff →
                </button>
              </div>

              <div style={{ padding: "0.75rem", background: "var(--bg-subtle)", borderRadius: "var(--radius-md)", whiteSpace: "pre-wrap", fontSize: "0.86rem" }}>
                {app.prompt}
              </div>

              {isPending ? (
                <>
                  <div style={{ display: "grid", gridTemplateColumns: "2fr 1fr", gap: "0.6rem" }}>
                    <input
                      className="zf-input"
                      placeholder="审批意见 / Guide 补充要求 / Reject 返工说明"
                      value={feedbackMap[app.id] || ""}
                      onChange={(e) => setFeedbackMap((m) => ({ ...m, [app.id]: e.target.value }))}
                    />
                    {candidateNodes.length > 0 ? (
                      <select
                        className="zf-select"
                        value={rejectMap[app.id] ?? app.reject_to ?? ""}
                        onChange={(e) => setRejectMap((m) => ({ ...m, [app.id]: e.target.value }))}
                      >
                        <option value="">默认返工节点 ({app.reject_to || "自动"})</option>
                        {candidateNodes.map((n) => (
                          <option key={n.id} value={n.id}>
                            退回: {n.title || n.id}
                          </option>
                        ))}
                      </select>
                    ) : (
                      <input
                        className="zf-input"
                        placeholder={`打回节点 (${app.reject_to || "默认上游"})`}
                        value={rejectMap[app.id] ?? app.reject_to ?? ""}
                        onChange={(e) => setRejectMap((m) => ({ ...m, [app.id]: e.target.value }))}
                      />
                    )}
                  </div>
                  <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
                    <button className="zf-btn zf-btn-primary" disabled={busyId === app.id} onClick={() => void decide(app, "approve")}>
                      {dict.approve}
                    </button>
                    <button className="zf-btn" disabled={busyId === app.id} onClick={() => void decide(app, "guide")}>
                      {dict.guide}
                    </button>
                    <button className="zf-btn zf-btn-danger" disabled={busyId === app.id} onClick={() => void decide(app, "reject")}>
                      {dict.reject}
                    </button>
                  </div>
                </>
              ) : (
                <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>
                  决策结果: <strong>{app.decision || app.status}</strong> {app.feedback ? `· 意见: ${app.feedback}` : ""}
                </div>
              )}
            </div>
          );
        })
      )}
    </div>
  );
}
