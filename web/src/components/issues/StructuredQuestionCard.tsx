import { useMemo, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { IssueCommentRecord } from "../../types/flow";
import type { StructuredQuestionSpec } from "../../types/flowExt";
import { IconCheck } from "../ui/Icons";

interface Props {
  issueId: string;
  comment: IssueCommentRecord;
  onAnswered: (updated: IssueCommentRecord) => void;
  onError: (msg: string) => void;
}

/** 评论流内嵌结构化澄清提问卡片：支持多题切换、逐项勾选、其他补充与已答回显。 */
export function StructuredQuestionCard({ issueId, comment, onAnswered, onError }: Props) {
  const spec: StructuredQuestionSpec | null | undefined = comment.question_json;
  const [activeIdx, setActiveIdx] = useState(0);
  const [draft, setDraft] = useState<Record<string, unknown>>({});
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);

  const answered = comment.question_answer_json;
  const questions = spec?.questions ?? [];
  const current = questions[Math.min(activeIdx, Math.max(0, questions.length - 1))];

  const missingRequired = useMemo(() => {
    return questions.filter((q) => {
      if (!q.required) return false;
      const v = draft[q.id];
      if (v === undefined || v === null || v === "") return true;
      if (Array.isArray(v) && v.length === 0) return true;
      return false;
    });
  }, [questions, draft]);

  if (!spec || questions.length === 0) return null;

  async function handleSubmit() {
    if (missingRequired.length > 0) {
      onError(`请先完成必填问题：${missingRequired[0].label}`);
      return;
    }
    setBusy(true);
    try {
      const updated = await flowExtApi.answerIssueQuestion(issueId, comment.id, {
        answers: draft,
        note: note.trim() || undefined,
      });
      onAnswered(updated);
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      style={{
        border: `1px solid ${answered ? "var(--status-success)" : "var(--border-strong)"}`,
        borderRadius: "var(--radius-md)",
        background: "var(--bg-surface)",
        padding: "0.7rem",
        display: "grid",
        gap: "0.55rem",
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
        <strong style={{ fontSize: "0.84rem" }}>{spec.title}</strong>
        <span className="zf-badge" style={answered ? { color: "var(--status-success)", borderColor: "var(--status-success)" } : undefined}>
          {answered ? "已澄清作答" : `待回答 (${questions.length} 题)`}
        </span>
      </div>
      {spec.summary && <div style={{ fontSize: "0.76rem", color: "var(--text-secondary)" }}>{spec.summary}</div>}

      {answered ? (
        <div style={{ display: "grid", gap: 6, fontSize: "0.78rem" }}>
          {questions.map((q) => {
            const val = answered.answers?.[q.id];
            const text = Array.isArray(val) ? val.join("、") : val === undefined ? "-" : String(val);
            return (
              <div key={q.id} style={{ padding: "0.35rem 0.5rem", background: "var(--bg-subtle)", borderRadius: 6 }}>
                <div style={{ color: "var(--text-muted)", fontSize: "0.72rem" }}>{q.label}</div>
                <div style={{ fontWeight: 600, marginTop: 2 }}>{text}</div>
              </div>
            );
          })}
          {answered.note && <div style={{ color: "var(--text-secondary)" }}>补充说明：{answered.note}</div>}
        </div>
      ) : (
        <>
          {questions.length > 1 && (
            <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
              {questions.map((q, idx) => {
                const filled = draft[q.id] !== undefined && draft[q.id] !== "" && (!Array.isArray(draft[q.id]) || (draft[q.id] as unknown[]).length > 0);
                return (
                  <button
                    key={q.id}
                    className={`zf-btn ${idx === activeIdx ? "zf-btn-primary" : ""}`}
                    style={{ fontSize: "0.7rem", padding: "0.18rem 0.48rem" }}
                    onClick={() => setActiveIdx(idx)}
                  >
                    Q{idx + 1}{filled ? " ✓" : q.required ? " *" : ""}
                  </button>
                );
              })}
            </div>
          )}

          {current && (
            <fieldset style={{ display: "grid", gap: 6, padding: "0.5rem", background: "var(--bg-subtle)", borderRadius: 6, border: "none", margin: 0 }}>
              <legend style={{ fontSize: "0.8rem", fontWeight: 600, padding: 0 }}>
                {current.label} {current.required && <span style={{ color: "var(--status-danger)" }}>*</span>}
              </legend>
              {current.description && <div style={{ fontSize: "0.73rem", color: "var(--text-muted)" }}>{current.description}</div>}

              {current.kind === "single_select" && (
                <div role="radiogroup" aria-label={current.label} style={{ display: "grid", gap: 4 }}>
                  {(current.options ?? []).map((opt) => (
                    <label key={opt} style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem", cursor: "pointer" }}>
                      <input
                        type="radio"
                        name={`q-${comment.id}-${current.id}`}
                        checked={draft[current.id] === opt}
                        onChange={() => setDraft((p) => ({ ...p, [current.id]: opt }))}
                      />
                      <span>{opt}</span>
                    </label>
                  ))}
                  {spec.allow_other && (
                    <input
                      className="zf-input"
                      style={{ fontSize: "0.76rem" }}
                      placeholder="其他补充值（将覆盖单选）"
                      value={typeof draft[current.id] === "string" && !(current.options ?? []).includes(String(draft[current.id])) ? String(draft[current.id]) : ""}
                      onChange={(e) => setDraft((p) => ({ ...p, [current.id]: e.target.value }))}
                    />
                  )}
                </div>
              )}

              {current.kind === "multi_select" && (
                <div style={{ display: "grid", gap: 4 }}>
                  {(current.options ?? []).map((opt) => {
                    const arr = Array.isArray(draft[current.id]) ? (draft[current.id] as string[]) : [];
                    const checked = arr.includes(opt);
                    return (
                      <label key={opt} style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem", cursor: "pointer" }}>
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={(e) => {
                            const next = e.target.checked ? [...arr, opt] : arr.filter((x) => x !== opt);
                            setDraft((p) => ({ ...p, [current.id]: next }));
                          }}
                        />
                        <span>{opt}</span>
                      </label>
                    );
                  })}
                </div>
              )}

              {current.kind === "boolean" && (
                <div role="radiogroup" aria-label={current.label} style={{ display: "flex", gap: 14, fontSize: "0.78rem" }}>
                  <label style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                    <input
                      type="radio"
                      name={`q-bool-${comment.id}-${current.id}`}
                      checked={draft[current.id] === true}
                      onChange={() => setDraft((p) => ({ ...p, [current.id]: true }))}
                    />
                    <span>是 / 确认同意</span>
                  </label>
                  <label style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                    <input
                      type="radio"
                      name={`q-bool-${comment.id}-${current.id}`}
                      checked={draft[current.id] === false}
                      onChange={() => setDraft((p) => ({ ...p, [current.id]: false }))}
                    />
                    <span>否 / 不采用</span>
                  </label>
                </div>
              )}

              {current.kind === "text" && (
                <textarea
                  className="zf-textarea"
                  rows={2}
                  placeholder={current.placeholder || "请输入澄清答复…"}
                  value={String(draft[current.id] ?? "")}
                  onChange={(e) => setDraft((p) => ({ ...p, [current.id]: e.target.value }))}
                />
              )}
            </fieldset>
          )}

          <input
            className="zf-input"
            style={{ fontSize: "0.76rem" }}
            placeholder="可选：全局补充说明…"
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
            <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
              {missingRequired.length > 0 ? `还差 ${missingRequired.length} 个必填项` : "已满足提交条件"}
            </span>
            <button
              className="zf-btn zf-btn-primary"
              disabled={busy || missingRequired.length > 0}
              onClick={() => void handleSubmit()}
            >
              <IconCheck size={13} /> 提交澄清答复
            </button>
          </div>
        </>
      )}
    </div>
  );
}
