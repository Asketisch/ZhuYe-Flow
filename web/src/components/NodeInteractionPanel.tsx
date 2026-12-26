import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import { computePredecessorIds } from "../studio/dagControls";
import type { ApprovalRecord, InputFieldSpec, RunRecord, WorkflowIr } from "../types/flow";
import { composeFeedbackWithReview, type ReviewCommentItem } from "../utils/reviewComments";
import { IconAlert, IconCheck, IconPlay, IconRefresh } from "./ui/Icons";

interface Props {
  run: RunRecord;
  approvals: ApprovalRecord[];
  ir: WorkflowIr;
  reviewComments?: ReviewCommentItem[];
  onClearReviewComments?: () => void;
  onDone: () => Promise<void> | void;
  onNotify: { success: (msg: string) => void; error: (msg: string) => void };
}

function initialValuesForSchema(schema: InputFieldSpec[]): Record<string, unknown> {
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

function InteractionCard({
  runId,
  app,
  ir,
  reviewComments = [],
  onClearReviewComments,
  onDone,
  onNotify,
}: {
  runId: string;
  app: ApprovalRecord;
  ir: WorkflowIr;
  reviewComments?: ReviewCommentItem[];
  onClearReviewComments?: () => void;
  onDone: () => Promise<void> | void;
  onNotify: { success: (msg: string) => void; error: (msg: string) => void };
}) {
  const schema = app.input_schema || [];
  const [values, setValues] = useState<Record<string, unknown>>(() => initialValuesForSchema(schema));
  const [feedback, setFeedback] = useState("");
  const [jumpTarget, setJumpTarget] = useState(app.reject_to || "");
  const [attachReview, setAttachReview] = useState(true);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setValues(initialValuesForSchema(app.input_schema || []));
    setJumpTarget(app.reject_to || "");
  }, [app.id]);

  const { predecessors, distanceMap } = computePredecessorIds(ir, app.node_id, true);
  const kind = app.interaction_kind || "approval";
  const phase = app.interaction_phase || "before";
  const baseline = initialValuesForSchema(schema);
  const isDirty =
    feedback.trim().length > 0 ||
    (attachReview && reviewComments.length > 0) ||
    schema.some((f) => JSON.stringify(values[f.name]) !== JSON.stringify(baseline[f.name]));

  const primaryAction: "continue" | "submit" | "approve" | "guide" =
    kind === "input"
      ? "submit"
      : kind === "breakpoint"
        ? schema.length > 0
          ? "submit"
          : "continue"
        : isDirty && schema.length === 0
          ? "guide"
          : "approve";

  const collectAndValidateValues = (): Record<string, unknown> | null => {
    const out: Record<string, unknown> = {};
    for (const field of schema) {
      const raw = values[field.name];
      if (field.field_type === "number") {
        if (raw === "" || raw === undefined || raw === null) {
          if (field.required) {
            onNotify.error(`字段 ${field.label || field.name} 为必填数字`);
            return null;
          }
          continue;
        }
        const n = Number(raw);
        if (Number.isNaN(n)) {
          onNotify.error(`字段 ${field.label || field.name} 必须是有效数字`);
          return null;
        }
        out[field.name] = n;
      } else if (field.field_type === "json") {
        if (typeof raw === "string") {
          const trimmed = raw.trim();
          if (!trimmed) {
            if (field.required) {
              onNotify.error(`字段 ${field.label || field.name} 不能为空`);
              return null;
            }
            continue;
          }
          try {
            out[field.name] = JSON.parse(trimmed);
          } catch {
            onNotify.error(`字段 ${field.label || field.name} 不是合法 JSON`);
            return null;
          }
        } else if (raw !== undefined) {
          out[field.name] = raw;
        }
      } else if (field.field_type === "boolean") {
        out[field.name] = Boolean(raw);
      } else if (field.field_type === "multi_select") {
        const arr = Array.isArray(raw) ? raw : [];
        if (field.required && arr.length === 0) {
          onNotify.error(`请至少选择一项 ${field.label || field.name}`);
          return null;
        }
        out[field.name] = arr;
      } else {
        const text = raw === undefined || raw === null ? "" : String(raw);
        if (field.required && !text.trim()) {
          onNotify.error(`请填写必填字段 ${field.label || field.name}`);
          return null;
        }
        if (text !== "") out[field.name] = text;
      }
    }
    return out;
  };

  async function submitAction(action: "continue" | "submit" | "approve" | "guide" | "jump" | "reject" | "ignore") {
    let parsedValues: Record<string, unknown> | undefined;
    if (action === "submit" || (schema.length > 0 && (action === "approve" || action === "continue"))) {
      const checked = collectAndValidateValues();
      if (!checked) return;
      parsedValues = checked;
    }
    if (action === "jump" && !jumpTarget) {
      onNotify.error("请先选择要回跳的前置节点");
      return;
    }
    const mergedFeedback =
      attachReview && reviewComments.length > 0 && action !== "ignore"
        ? composeFeedbackWithReview(feedback, reviewComments)
        : feedback.trim();
    setBusy(true);
    try {
      await flowExtApi.submitNodeInput(runId, app.node_id, {
        action,
        values: parsedValues,
        feedback: mergedFeedback || undefined,
        jump_to: action === "jump" || action === "reject" ? jumpTarget || undefined : undefined,
        lock_version: app.lock_version,
      });
      onNotify.success(`节点 ${app.node_id} 已处理 (${action})`);
      setFeedback("");
      if (attachReview && reviewComments.length > 0 && action !== "ignore") {
        onClearReviewComments?.();
      }
      await onDone();
    } catch (e) {
      onNotify.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="zf-card"
      style={{ borderColor: "var(--status-warning)", display: "grid", gap: "0.6rem" }}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && !busy) {
          e.preventDefault();
          void submitAction(primaryAction);
        }
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <IconAlert size={16} />
          <strong>
            {kind === "breakpoint"
              ? "断点暂停"
              : kind === "input"
                ? "等待人工输入"
                : "人工审批关口"}
            ：#{app.node_id}
          </strong>
          <span className="zf-badge">
            {phase === "after" ? "执行后" : phase === "during" ? "执行中" : "执行前"}
          </span>
          {app.node_attempt && <span className="zf-badge">第 {app.node_attempt} 次</span>}
          {isDirty && (
            <span className="zf-badge" style={{ color: "var(--accent-amber)", borderColor: "var(--accent-amber)" }}>
              已编辑
            </span>
          )}
        </div>
        <span style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>
          {new Date(app.created_at).toLocaleString()}
        </span>
      </div>

      <div style={{ fontSize: "0.86rem", whiteSpace: "pre-wrap" }}>{app.prompt}</div>

      {reviewComments.length > 0 && (
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            padding: "0.4rem 0.6rem",
            borderRadius: 6,
            background: "var(--bg-subtle)",
            border: "1px solid var(--accent-amber)",
            fontSize: "0.76rem",
            gap: 8,
            flexWrap: "wrap",
          }}
        >
          <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
            <input type="checkbox" checked={attachReview} onChange={(e) => setAttachReview(e.target.checked)} />
            已附带 <strong>{reviewComments.length}</strong> 条 Diff 行级批注
          </label>
          {onClearReviewComments && (
            <button type="button" className="zf-btn" style={{ fontSize: "0.7rem", padding: "0.1rem 0.45rem" }} onClick={onClearReviewComments}>
              清空批注
            </button>
          )}
        </div>
      )}

      {schema.length > 0 && (
        <div style={{ display: "grid", gap: "0.5rem", padding: "0.6rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
          {schema.map((field) => {
            const val = values[field.name];
            const setVal = (v: unknown) => setValues((prev) => ({ ...prev, [field.name]: v }));
            return (
              <label key={field.name} style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>
                  {field.label || field.name}{" "}
                  {field.required && <span style={{ color: "var(--status-danger)" }}>*</span>}
                  {field.description && (
                    <span style={{ color: "var(--text-muted)", marginLeft: 6 }}>{field.description}</span>
                  )}
                </span>
                {field.field_type === "textarea" || field.field_type === "json" ? (
                  <textarea
                    className="zf-textarea"
                    rows={3}
                    placeholder={field.placeholder || (field.field_type === "json" ? '{"key": "value"}' : "")}
                    style={field.field_type === "json" ? { fontFamily: "var(--font-mono)" } : undefined}
                    value={typeof val === "string" ? val : JSON.stringify(val ?? "", null, 2)}
                    onChange={(e) => setVal(e.target.value)}
                  />
                ) : field.field_type === "boolean" ? (
                  <input
                    type="checkbox"
                    checked={Boolean(val)}
                    onChange={(e) => setVal(e.target.checked)}
                  />
                ) : field.field_type === "select" ? (
                  <select
                    className="zf-select"
                    value={String(val ?? "")}
                    onChange={(e) => setVal(e.target.value)}
                  >
                    <option value="">请选择…</option>
                    {(field.options || []).map((opt) => (
                      <option key={opt} value={opt}>
                        {opt}
                      </option>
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
                            onChange={(e) => {
                              const next = e.target.checked
                                ? [...arr, opt]
                                : arr.filter((x) => x !== opt);
                              setVal(next);
                            }}
                          />
                          {opt}
                        </label>
                      );
                    })}
                  </div>
                ) : (
                  <input
                    className="zf-input"
                    type={
                      field.field_type === "secret"
                        ? "password"
                        : field.field_type === "number"
                          ? "number"
                          : "text"
                    }
                    placeholder={field.placeholder || ""}
                    value={String(val ?? "")}
                    onChange={(e) => setVal(e.target.value)}
                  />
                )}
              </label>
            );
          })}
        </div>
      )}

      <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center" }}>
        <input
          className="zf-input"
          style={{ flex: "1 1 200px" }}
          placeholder="审批意见 / 人工引导或回跳说明（⌘/Ctrl+Enter 提交）…"
          value={feedback}
          onChange={(e) => setFeedback(e.target.value)}
        />
        <select
          className="zf-select"
          value={jumpTarget}
          onChange={(e) => setJumpTarget(e.target.value)}
          title="仅展示当前节点的拓扑前置祖先与节点自身"
        >
          <option value="">回跳前置节点: 自动 / 默认</option>
          {predecessors.map((pid) => (
            <option key={pid} value={pid}>
              {pid === app.node_id ? `${pid} (本节点重跑)` : `${pid} (-${distanceMap[pid]} 步)`}
            </option>
          ))}
        </select>

        {kind === "breakpoint" && (
          <button
            className="zf-btn zf-btn-primary"
            disabled={busy}
            onClick={() => void submitAction(primaryAction)}
          >
            <IconPlay size={13} /> {isDirty ? "提交编辑并继续" : "继续执行"}
          </button>
        )}
        {kind === "input" && (
          <button
            className="zf-btn zf-btn-primary"
            disabled={busy}
            onClick={() => void submitAction("submit")}
          >
            <IconCheck size={13} /> {isDirty ? "提交编辑并继续" : "提交输入并继续"}
          </button>
        )}
        {kind === "approval" && (
          <>
            <button
              className="zf-btn zf-btn-primary"
              disabled={busy}
              onClick={() => void submitAction(primaryAction)}
            >
              {isDirty ? "提交编辑 (Guide)" : "通过 Accept"}
            </button>
            {isDirty && (
              <button
                className="zf-btn"
                disabled={busy}
                onClick={() => void submitAction("approve")}
              >
                直接通过
              </button>
            )}
          </>
        )}
        {isDirty && (
          <button
            className="zf-btn"
            disabled={busy}
            onClick={() => {
              setValues(initialValuesForSchema(schema));
              setFeedback("");
            }}
          >
            重置
          </button>
        )}
        {jumpTarget && (
          <button
            className="zf-btn"
            disabled={busy}
            onClick={() => void submitAction("jump")}
          >
            <IconRefresh size={13} /> 跳转到 {jumpTarget}
          </button>
        )}
        <button
          className="zf-btn"
          disabled={busy}
          title="优雅跳过此关口并记为 ignored（不视为失败）"
          onClick={() => void submitAction("ignore")}
        >
          跳过
        </button>
        <button
          className="zf-btn zf-btn-danger"
          disabled={busy}
          onClick={() => void submitAction("reject")}
        >
          驳回
        </button>
      </div>
    </div>
  );
}

/** 渲染当前 Run 所有挂起的断点/输入/审批交互卡片 */
export function NodeInteractionPanel({
  run,
  approvals,
  ir,
  reviewComments,
  onClearReviewComments,
  onDone,
  onNotify,
}: Props) {
  const pendingList = approvals.filter((a) => a.status === "pending");
  if (pendingList.length === 0) return null;

  return (
    <div style={{ display: "grid", gap: "0.55rem" }}>
      {pendingList.map((app) => (
        <InteractionCard
          key={app.id}
          runId={run.id}
          app={app}
          ir={ir}
          reviewComments={reviewComments}
          onClearReviewComments={onClearReviewComments}
          onDone={onDone}
          onNotify={onNotify}
        />
      ))}
    </div>
  );
}
