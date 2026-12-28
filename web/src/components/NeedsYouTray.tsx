import { useEffect, useMemo, useRef, useState } from "react";
import { flowApi } from "../api/client";
import type { I18nDict } from "../i18n/translations";
import type { ApprovalRecord, RunRecord } from "../types/flow";
import { IconApprovals, IconCheck, IconClock } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";

interface Props {
  dict: I18nDict;
  approvals: ApprovalRecord[];
  runs: RunRecord[];
  onOpenApprovals: () => void;
  onOpenRun: (runId: string) => void;
  onRefresh: () => void;
}

function waitMinutes(iso: string): number {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return 0;
  return Math.max(0, Math.floor((Date.now() - ts) / 60000));
}

function fmtWait(mins: number): string {
  if (mins < 60) return `${mins}m`;
  return `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

/** 顶栏全局「待你处理 (Needs You)」轻量浮层：聚合审批、失败运行与自治比例。 */
export function NeedsYouTray({
  dict,
  approvals,
  runs,
  onOpenApprovals,
  onOpenRun,
  onRefresh,
}: Props) {
  const ui = useUiFeedback();
  const [open, setOpen] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const wrapRef = useRef<HTMLDivElement | null>(null);

  const stats = useMemo(() => {
    const weekAgo = Date.now() - 7 * 24 * 3600 * 1000;
    const activeRuns = runs.filter((r) =>
      ["running", "queued", "waiting_approval", "waiting_input", "paused"].includes(r.status),
    );
    const failedRuns = runs.filter((r) => r.status === "failed").slice(0, 4);
    const autoDone7d = runs.filter((r) => {
      if (r.status !== "succeeded") return false;
      const t = Date.parse(r.finished_at || r.created_at);
      return Number.isFinite(t) && t >= weekAgo;
    }).length;
    const overdueCount = approvals.filter((a) => waitMinutes(a.created_at) >= 60).length;
    return { activeRuns, failedRuns, autoDone7d, overdueCount };
  }, [approvals, runs]);

  const badgeCount = approvals.length + stats.failedRuns.length;

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    const onClickOutside = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onClickOutside);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("mousedown", onClickOutside);
    };
  }, [open]);

  async function quickApprove(app: ApprovalRecord) {
    const ok = await ui.confirm({
      title: dict.needsYouQuickApprove,
      message: `#${app.node_id}: ${app.prompt.slice(0, 120)}`,
    });
    if (!ok) return;
    setBusyId(app.id);
    try {
      await flowApi.decideApproval(app.id, {
        decision: "approve",
        lock_version: app.lock_version,
      });
      ui.success(dict.approve);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
      onRefresh();
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div ref={wrapRef} style={{ position: "relative" }}>
      <button
        type="button"
        className="zf-btn"
        aria-expanded={open}
        aria-label={`${dict.needsYouLabel} (${badgeCount})`}
        onClick={() => setOpen((v) => !v)}
        style={{
          borderColor:
            stats.overdueCount > 0 || stats.failedRuns.length > 0
              ? "var(--status-warning)"
              : undefined,
        }}
      >
        <IconApprovals size={14} />
        <span className="zf-hide-compact">{dict.needsYouLabel}</span>
        {badgeCount > 0 && (
          <span
            className="zf-badge"
            style={{
              padding: "0 0.42rem",
              fontSize: "0.7rem",
              color:
                stats.overdueCount > 0
                  ? "var(--status-danger)"
                  : "var(--status-warning)",
              borderColor:
                stats.overdueCount > 0
                  ? "var(--status-danger)"
                  : "var(--status-warning)",
              background:
                stats.overdueCount > 0
                  ? "var(--status-danger-soft)"
                  : "var(--status-warning-soft)",
            }}
          >
            {badgeCount}
          </span>
        )}
      </button>

      {open && (
        <div
          role="dialog"
          aria-label={dict.needsYouLabel}
          className="zf-card"
          style={{
            position: "absolute",
            top: "calc(100% + 6px)",
            right: 0,
            zIndex: 420,
            width: "min(390px, 90vw)",
            padding: "0.8rem",
            display: "grid",
            gap: "0.65rem",
            background: "var(--surface-popup, var(--bg-surface))",
            borderColor: "var(--border-strong)",
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
            <strong style={{ fontSize: "0.88rem" }}>{dict.needsYouLabel}</strong>
            <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
              {dict.needsYouActiveCount} {stats.activeRuns.length} · {dict.needsYouAutoDone7d} {stats.autoDone7d}
            </span>
          </div>

          {approvals.length === 0 && stats.failedRuns.length === 0 && (
            <div style={{ fontSize: "0.79rem", color: "var(--text-muted)", padding: "0.35rem 0" }}>
              {dict.needsYouEmpty}
            </div>
          )}

          {approvals.length > 0 && (
            <div style={{ display: "grid", gap: "0.4rem" }}>
              <div style={{ fontSize: "0.72rem", color: "var(--text-muted)", fontWeight: 600 }}>
                {dict.needsYouPendingApprovals} ({approvals.length})
              </div>
              {approvals.slice(0, 4).map((app) => {
                const mins = waitMinutes(app.created_at);
                const overdue = mins >= 60;
                const canQuickApprove =
                  (app.interaction_kind || "approval") === "approval" &&
                  (!app.input_schema || app.input_schema.length === 0);
                return (
                  <div
                    key={app.id}
                    style={{
                      padding: "0.5rem 0.6rem",
                      borderRadius: "var(--radius-sm)",
                      background: "var(--bg-subtle)",
                      border: `1px solid ${overdue ? "var(--status-danger)" : "var(--border-subtle)"}`,
                      display: "grid",
                      gap: "0.32rem",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", gap: 6, alignItems: "center" }}>
                      <span style={{ fontFamily: "var(--font-mono)", fontSize: "0.73rem", fontWeight: 600 }}>
                        #{app.node_id}
                      </span>
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 3,
                          fontSize: "0.69rem",
                          color: overdue ? "var(--status-danger)" : "var(--text-muted)",
                        }}
                      >
                        <IconClock size={11} />
                        {fmtWait(mins)}
                        {overdue ? ` · ${dict.needsYouOverdue}` : ""}
                      </span>
                    </div>
                    <div
                      style={{
                        fontSize: "0.75rem",
                        color: "var(--text-secondary)",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                    >
                      {app.prompt}
                    </div>
                    <div style={{ display: "flex", gap: 6, justifyContent: "flex-end" }}>
                      <button
                        type="button"
                        className="zf-btn"
                        style={{ fontSize: "0.7rem", padding: "0.14rem 0.48rem" }}
                        onClick={() => {
                          setOpen(false);
                          onOpenRun(app.run_id);
                        }}
                      >
                        Run #{app.run_id.slice(0, 6)}
                      </button>
                      {canQuickApprove && (
                        <button
                          type="button"
                          className="zf-btn zf-btn-primary"
                          style={{ fontSize: "0.7rem", padding: "0.14rem 0.48rem" }}
                          disabled={busyId === app.id}
                          onClick={() => void quickApprove(app)}
                        >
                          <IconCheck size={11} /> {dict.needsYouQuickApprove}
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {stats.failedRuns.length > 0 && (
            <div style={{ display: "grid", gap: "0.35rem" }}>
              <div style={{ fontSize: "0.72rem", color: "var(--text-muted)", fontWeight: 600 }}>
                {dict.needsYouFailedRuns} ({stats.failedRuns.length})
              </div>
              {stats.failedRuns.map((r) => (
                <button
                  key={r.id}
                  type="button"
                  className="zf-btn"
                  style={{
                    justifyContent: "space-between",
                    width: "100%",
                    fontSize: "0.75rem",
                    padding: "0.36rem 0.55rem",
                    borderColor: "var(--border-subtle)",
                  }}
                  onClick={() => {
                    setOpen(false);
                    onOpenRun(r.id);
                  }}
                >
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                    {r.workflow_snapshot.workflow.name}
                  </span>
                  <span style={{ color: "var(--status-danger)", fontFamily: "var(--font-mono)", fontSize: "0.69rem" }}>
                    #{r.id.slice(0, 6)}
                  </span>
                </button>
              ))}
            </div>
          )}

          <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: "0.45rem", display: "flex", justifyContent: "flex-end" }}>
            <button
              type="button"
              className="zf-btn"
              style={{ fontSize: "0.74rem", padding: "0.22rem 0.6rem" }}
              onClick={() => {
                setOpen(false);
                onOpenApprovals();
              }}
            >
              {dict.needsYouOpenAll} →
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
