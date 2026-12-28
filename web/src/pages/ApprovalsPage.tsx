import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { ApprovalEvidencePanel } from "../components/approvals/ApprovalEvidencePanel";
import { ApprovalMetaBanner, classifyApprovalRisk } from "../components/approvals/ApprovalMetaBanner";
import { IconCheck, IconClock } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import { computePredecessorIds } from "../studio/dagControls";
import type { I18nDict } from "../i18n/translations";
import type { ApprovalRecord, InputFieldSpec, WorkflowIr } from "../types/flow";
import type { ApprovalEvidenceSummary } from "../types/flowExt";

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

function buildInitialInputs(schema: InputFieldSpec[]): Record<string, unknown> {
  const init: Record<string, unknown> = {};
  for (const field of schema) {
    if (field.default !== undefined && field.default !== null) {
      init[field.name] = field.default;
    } else if (field.field_type === "boolean") {
      init[field.name] = false;
    } else if (field.field_type === "multi_select") {
      init[field.name] = [];
    } else {
      init[field.name] = "";
    }
  }
  return init;
}

function isApprovalDirty(
  app: ApprovalRecord,
  currentInputs: Record<string, unknown> | undefined,
  feedback: string,
): boolean {
  if (feedback.trim().length > 0) return true;
  const schema = app.input_schema || [];
  if (schema.length === 0 || !currentInputs) return false;
  const baseline = buildInitialInputs(schema);
  return schema.some((field) => {
    const cur = currentInputs[field.name];
    if (cur === undefined) return false;
    return JSON.stringify(cur) !== JSON.stringify(baseline[field.name]);
  });
}

export function ApprovalsPage({ dict, approvals, onRefresh, onOpenRun }: Props) {
  const ui = useUiFeedback();
  const [onlyPending, setOnlyPending] = useState(true);
  const [items, setItems] = useState<ApprovalRecord[]>(approvals);
  const [runWorkflowMap, setRunWorkflowMap] = useState<Record<string, WorkflowIr>>({});
  const [evidenceMap, setEvidenceMap] = useState<Record<string, ApprovalEvidenceSummary>>({});
  const [feedbackMap, setFeedbackMap] = useState<Record<string, string>>({});
  const [rejectMap, setRejectMap] = useState<Record<string, string>>({});
  const [inputMap, setInputMap] = useState<Record<string, Record<string, unknown>>>({});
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

  // 自动拉取关联 Run 的工作流图谱，仅展示当前节点的拓扑前置祖先作为回跳目标
  useEffect(() => {
    const missingRunIds = Array.from(new Set(items.filter((a) => !runWorkflowMap[a.run_id]).map((a) => a.run_id)));
    missingRunIds.slice(0, 8).forEach((rid) => {
      void flowApi
        .getRunDetail(rid)
        .then((d) => {
          setRunWorkflowMap((prev) => ({
            ...prev,
            [rid]: d.run.workflow_snapshot.workflow,
          }));
        })
        .catch(() => {});
    });
  }, [items]);

  async function decide(
    app: ApprovalRecord,
    decision: "approve" | "guide" | "reject" | "submit" | "continue" | "jump" | "ignore",
    rejectToOverride?: string,
  ) {
    let normalizedInputs: Record<string, unknown> | undefined = inputMap[app.id];
    const schema = app.input_schema || [];
    if (schema.length > 0 && decision !== "reject" && decision !== "ignore") {
      const merged: Record<string, unknown> = { ...(inputMap[app.id] || {}) };
      for (const field of schema) {
        const raw = merged[field.name] ?? field.default;
        if (field.field_type === "json" && typeof raw === "string") {
          const trimmed = raw.trim();
          if (trimmed) {
            try {
              merged[field.name] = JSON.parse(trimmed);
            } catch {
              ui.error(`字段 ${field.label || field.name} 不是合法 JSON`);
              return;
            }
          } else {
            delete merged[field.name];
          }
        } else if (raw !== undefined) {
          merged[field.name] = raw;
        }
      }
      normalizedInputs = merged;
    }
    setBusyId(app.id);
    try {
      await flowApi.decideApproval(app.id, {
        decision,
        feedback: feedbackMap[app.id]?.trim() || undefined,
        reject_to: rejectToOverride ?? (rejectMap[app.id] || app.reject_to || undefined),
        input_values: normalizedInputs,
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

  function resetDraft(app: ApprovalRecord) {
    setFeedbackMap((m) => ({ ...m, [app.id]: "" }));
    setInputMap((m) => {
      const next = { ...m };
      delete next[app.id];
      return next;
    });
  }

  function primaryDecisionFor(
    app: ApprovalRecord,
    dirty: boolean,
  ): "approve" | "guide" | "submit" | "continue" {
    const kind = app.interaction_kind || "approval";
    const schema = app.input_schema || [];
    if (kind === "input") return "submit";
    if (kind === "breakpoint") return schema.length > 0 ? "submit" : "continue";
    return dirty && schema.length === 0 ? "guide" : "approve";
  }

  async function handleBatchApprove() {
    const pending = items.filter((a) => a.status === "pending");
    if (pending.length === 0) return;
    const riskyCount = pending.filter((a) => {
      const ev = evidenceMap[a.id];
      return classifyApprovalRisk(a, ev) === "high" || ev?.proof_status === "missing";
    }).length;
    const warnSuffix =
      riskyCount > 0 ? `\n\n${dict.approvalBatchRiskWarning} (${riskyCount})。` : "";
    const ok = await ui.confirm({
      title: dict.approvalBatchConfirmTitle,
      message: `确定一次性 Approve 全部 ${pending.length} 条待处理审批？${warnSuffix}`,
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
          const wf = runWorkflowMap[app.run_id];
          const evidence = evidenceMap[app.id];
          const predecessorIds = wf ? computePredecessorIds(wf, app.node_id, true).predecessors : [];
          const candidateNodes = wf
            ? wf.nodes.filter((n) => predecessorIds.includes(n.id))
            : [];
          const schema = app.input_schema || [];
          const kind = app.interaction_kind || "approval";
          const isPending = app.status === "pending";
          const feedbackVal = feedbackMap[app.id] || "";
          const dirty = isApprovalDirty(app, inputMap[app.id], feedbackVal);
          const primaryDecision = primaryDecisionFor(app, dirty);
          const turnsExhausted = Boolean(evidence?.turns_exhausted);

          return (
            <div
              key={app.id}
              className="zf-card"
              style={{ display: "grid", gap: "0.7rem" }}
              onKeyDown={(e) => {
                if (isPending && (e.metaKey || e.ctrlKey) && e.key === "Enter" && busyId !== app.id) {
                  e.preventDefault();
                  void decide(app, primaryDecision);
                }
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>节点 #{app.node_id}</span>
                  <span className="zf-badge">{kind} · {app.interaction_phase || "before"}</span>
                  <span className="zf-badge">{app.status}</span>
                  <span className="zf-badge">lock v{app.lock_version}</span>
                  {dirty && isPending && (
                    <span className="zf-badge" style={{ color: "var(--accent-amber)", borderColor: "var(--accent-amber)" }}>
                      已编辑 · 将按修改提交
                    </span>
                  )}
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

              <ApprovalMetaBanner dict={dict} approval={app} evidence={evidence} />

              <ApprovalEvidencePanel
                dict={dict}
                approvalId={app.id}
                onOpenRun={onOpenRun}
                onLoaded={(summary) => setEvidenceMap((prev) => ({ ...prev, [app.id]: summary }))}
              />

              {isPending && schema.length > 0 && (
                <div style={{ display: "grid", gap: "0.45rem", padding: "0.6rem", borderRadius: 8, border: "1px solid var(--border-subtle)" }}>
                  {schema.map((field) => {
                    const rowVals = inputMap[app.id] || {};
                    const val =
                      rowVals[field.name] ??
                      field.default ??
                      (field.field_type === "boolean"
                        ? false
                        : field.field_type === "multi_select"
                          ? []
                          : "");
                    const setVal = (v: unknown) =>
                      setInputMap((m) => ({ ...m, [app.id]: { ...(m[app.id] || {}), [field.name]: v } }));
                    return (
                      <label key={field.name} style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                        <span>
                          {field.label || field.name}{" "}
                          {field.required && <span style={{ color: "var(--status-danger)" }}>*</span>}
                        </span>
                        {field.field_type === "textarea" || field.field_type === "json" ? (
                          <textarea
                            className="zf-textarea"
                            rows={3}
                            style={field.field_type === "json" ? { fontFamily: "var(--font-mono)" } : undefined}
                            placeholder={field.placeholder || (field.field_type === "json" ? '{"key":"value"}' : "")}
                            value={typeof val === "string" ? val : JSON.stringify(val ?? "", null, 2)}
                            onChange={(e) => setVal(e.target.value)}
                          />
                        ) : field.field_type === "boolean" ? (
                          <input type="checkbox" checked={Boolean(val)} onChange={(e) => setVal(e.target.checked)} />
                        ) : field.field_type === "select" ? (
                          <select className="zf-select" value={String(val)} onChange={(e) => setVal(e.target.value)}>
                            <option value="">请选择…</option>
                            {(field.options || []).map((opt) => (
                              <option key={opt} value={opt}>{opt}</option>
                            ))}
                          </select>
                        ) : field.field_type === "multi_select" ? (
                          <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                            {(field.options || []).map((opt) => {
                              const arr = Array.isArray(val) ? (val as string[]) : [];
                              const checked = arr.includes(opt);
                              return (
                                <label key={opt} style={{ display: "flex", alignItems: "center", gap: 4, fontSize: "0.76rem" }}>
                                  <input
                                    type="checkbox"
                                    checked={checked}
                                    onChange={(e) =>
                                      setVal(e.target.checked ? [...arr, opt] : arr.filter((x) => x !== opt))
                                    }
                                  />
                                  {opt}
                                </label>
                              );
                            })}
                          </div>
                        ) : (
                          <input
                            className="zf-input"
                            type={field.field_type === "secret" ? "password" : field.field_type === "number" ? "number" : "text"}
                            placeholder={field.placeholder || ""}
                            value={String(val)}
                            onChange={(e) =>
                              setVal(field.field_type === "number" && e.target.value !== "" ? Number(e.target.value) : e.target.value)
                            }
                          />
                        )}
                      </label>
                    );
                  })}
                </div>
              )}

              {isPending ? (
                <>
                  <div style={{ display: "grid", gridTemplateColumns: "2fr 1fr", gap: "0.6rem" }}>
                    <input
                      className="zf-input"
                      placeholder="审批意见 / 修订指导 / 返工说明（⌘/Ctrl+Enter 快速提交）"
                      value={feedbackVal}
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
                  <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
                    {turnsExhausted && (
                      <>
                        <button
                          className="zf-btn zf-btn-primary"
                          disabled={busyId === app.id}
                          onClick={() => void decide(app, "jump", app.node_id)}
                        >
                          {dict.retryThisNode}
                        </button>
                        <button
                          className="zf-btn"
                          disabled={busyId === app.id}
                          onClick={() => void decide(app, "ignore")}
                        >
                          {dict.stopAndSkip}
                        </button>
                      </>
                    )}
                    {!turnsExhausted && kind === "breakpoint" && (
                      <button
                        className="zf-btn zf-btn-primary"
                        disabled={busyId === app.id}
                        onClick={() => void decide(app, primaryDecision)}
                      >
                        {dirty ? dict.submitEdit : dict.continueBreakpoint}
                      </button>
                    )}
                    {!turnsExhausted && kind === "input" && (
                      <button
                        className="zf-btn zf-btn-primary"
                        disabled={busyId === app.id}
                        onClick={() => void decide(app, "submit")}
                      >
                        {dirty ? dict.submitEdit : dict.submitAndContinue}
                      </button>
                    )}
                    {!turnsExhausted && kind === "approval" && (
                      <>
                        <button
                          className="zf-btn zf-btn-primary"
                          disabled={busyId === app.id}
                          onClick={() => void decide(app, primaryDecision)}
                        >
                          {dirty ? dict.submitEdit : dict.approve}
                        </button>
                        {dirty && (
                          <button
                            className="zf-btn"
                            disabled={busyId === app.id}
                            onClick={() => void decide(app, "approve")}
                          >
                            {dict.approve}
                          </button>
                        )}
                      </>
                    )}
                    {dirty && (
                      <button
                        className="zf-btn"
                        disabled={busyId === app.id}
                        onClick={() => resetDraft(app)}
                      >
                        {dict.resetEdit}
                      </button>
                    )}
                    {(rejectMap[app.id] || "").trim() && (
                      <button className="zf-btn" disabled={busyId === app.id} onClick={() => void decide(app, "jump")}>
                        {dict.jumpToPredecessor}
                      </button>
                    )}
                    {!turnsExhausted && (
                      <button
                        className="zf-btn"
                        disabled={busyId === app.id}
                        title="优雅跳过此关口并记为 ignored（不视为失败）"
                        onClick={() => void decide(app, "ignore")}
                      >
                        {dict.ignoreApproval}
                      </button>
                    )}
                    <button
                      className="zf-btn zf-btn-danger"
                      style={{ marginLeft: "auto" }}
                      disabled={busyId === app.id}
                      onClick={() => void decide(app, "reject")}
                    >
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
