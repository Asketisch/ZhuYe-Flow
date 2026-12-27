import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { RepositoryRecord, WorkflowRecord } from "../../types/flow";
import type { TriageItemSummary } from "../../types/flowExt";
import { isEditableTarget } from "../../utils/shortcutEngine";
import { IconCheck, IconPlus, IconTrash } from "../ui/Icons";
import { RichMarkdown } from "../ui/RichMarkdown";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  projectId: string;
  workflows: WorkflowRecord[];
  repositories: RepositoryRecord[];
  refreshKey?: number;
  onPendingCountChange?: (count: number) => void;
  onAccepted?: () => void;
  onOpenRun: (runId: string) => void;
}

const STATUS_TABS = ["pending", "snoozed", "accepted", "declined", "duplicate", ""] as const;

export function TriagePanel({
  projectId,
  workflows,
  repositories,
  refreshKey = 0,
  onPendingCountChange,
  onAccepted,
  onOpenRun,
}: Props) {
  const ui = useUiFeedback();
  const [statusFilter, setStatusFilter] = useState<string>("pending");
  const [items, setItems] = useState<TriageItemSummary[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [ignoredSuggestions, setIgnoredSuggestions] = useState<Record<string, boolean>>({});
  const [appliedPriority, setAppliedPriority] = useState<Record<string, string>>({});
  const [appliedWorkflow, setAppliedWorkflow] = useState<Record<string, string>>({});
  const pendingSelectRef = useRef<string | null>(null);
  const reqSeqRef = useRef(0);

  const [showCreate, setShowCreate] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newSource, setNewSource] = useState("manual");
  const [newRepoId, setNewRepoId] = useState("");

  const load = useCallback(
    async (filter = statusFilter, preferId?: string | null) => {
      const seq = ++reqSeqRef.current;
      setLoading(true);
      setLoadErr(null);
      try {
        const res = await flowExtApi.listTriage(projectId, filter || undefined);
        if (seq !== reqSeqRef.current) return;
        const list = res.items || [];
        setItems(list);
        if (filter === "pending") {
          onPendingCountChange?.(list.length);
        } else {
          void flowExtApi
            .listTriage(projectId, "pending")
            .then((p) => {
              if (seq === reqSeqRef.current) onPendingCountChange?.(p.items.length);
            })
            .catch(() => {});
        }
        const preferred = preferId ?? pendingSelectRef.current;
        pendingSelectRef.current = null;
        setSelectedId((prev) => {
          if (preferred && list.some((it) => it.issue_id === preferred)) return preferred;
          if (prev && list.some((it) => it.issue_id === prev)) return prev;
          return list[0]?.issue_id ?? null;
        });
      } catch (e) {
        if (seq !== reqSeqRef.current) return;
        const msg = e instanceof Error ? e.message : String(e);
        setLoadErr(msg);
        ui.error(msg);
      } finally {
        if (seq === reqSeqRef.current) setLoading(false);
      }
    },
    [projectId, statusFilter, onPendingCountChange, ui],
  );

  useEffect(() => {
    void load(statusFilter);
  }, [load, statusFilter, refreshKey]);

  // 支持 ↑ / ↓ 在分诊队列中快速切项（输入控件聚焦时自动让路）
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      if (isEditableTarget(e.target)) return;
      if (items.length === 0) return;
      const idx = items.findIndex((i) => i.issue_id === selectedId);
      const nextIdx =
        e.key === "ArrowDown"
          ? Math.min(items.length - 1, Math.max(0, idx + 1))
          : Math.max(0, idx <= 0 ? 0 : idx - 1);
      if (items[nextIdx]) {
        e.preventDefault();
        setSelectedId(items[nextIdx].issue_id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [items, selectedId]);

  const selected = useMemo(
    () => items.find((i) => i.issue_id === selectedId) ?? null,
    [items, selectedId],
  );

  async function handleCreate() {
    if (!newTitle.trim()) return;
    try {
      const created = await flowExtApi.createTriage(projectId, {
        title: newTitle.trim(),
        description: newDesc.trim(),
        source: newSource.trim() || "manual",
        repository_id: newRepoId || null,
      });
      setNewTitle("");
      setNewDesc("");
      setShowCreate(false);
      ui.success(`已收入分诊队列 #${created.seq_num}`);
      pendingSelectRef.current = created.issue_id;
      if (statusFilter === "pending") {
        await load("pending", created.issue_id);
      } else {
        setStatusFilter("pending");
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function decide(
    item: TriageItemSummary,
    payload: Parameters<typeof flowExtApi.decideTriage>[1],
    label: string,
  ) {
    if (payload.action === "decline") {
      const ok = await ui.confirm({
        title: "拒绝分诊项",
        message: `确定拒绝并移出 #${item.seq_num} ${item.title}？`,
        danger: true,
      });
      if (!ok) return;
    }
    const idx = items.findIndex((x) => x.issue_id === item.issue_id);
    const fallbackNextId = items[idx + 1]?.issue_id ?? items[idx - 1]?.issue_id ?? null;
    setBusyId(item.issue_id);
    try {
      const res = await flowExtApi.decideTriage(item.issue_id, {
        ...payload,
        apply_priority: payload.apply_priority ?? appliedPriority[item.issue_id] ?? undefined,
        apply_workflow_id: payload.apply_workflow_id ?? appliedWorkflow[item.issue_id] ?? undefined,
      });
      ui.success(
        res.dispatched_run_id
          ? `${label}，已派发 Run ${res.dispatched_run_id.slice(0, 8)}`
          : label,
      );
      if (payload.action === "accept") {
        onAccepted?.();
      }
      await load(statusFilter, fallbackNextId);
      if (res.dispatched_run_id) {
        onOpenRun(res.dispatched_run_id);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  }

  async function handleDelete(item: TriageItemSummary) {
    const ok = await ui.confirm({
      title: "删除分诊项",
      message: `确定删除分诊记录 #${item.seq_num} ${item.title}？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.deleteTriage(item.issue_id);
      ui.success("已删除分诊项");
      await load(statusFilter);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  const snooze24hIso = () => new Date(Date.now() + 24 * 60 * 60 * 1000).toISOString();

  return (
    <div style={{ display: "grid", gap: "0.75rem" }}>
      {loadErr && (
        <div
          className="zf-card"
          style={{ display: "flex", justifyContent: "space-between", alignItems: "center", color: "var(--status-danger)", fontSize: "0.82rem" }}
        >
          <span>加载失败：{loadErr}</span>
          <button type="button" className="zf-btn" onClick={() => void load(statusFilter)}>
            重试
          </button>
        </div>
      )}
      <div
        className="zf-card"
        style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}
      >
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
          <strong style={{ marginRight: 6 }}>分诊收件箱 (Triage)</strong>
          {loading && <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>加载中…</span>}
          {STATUS_TABS.map((st) => (
            <button
              key={st || "all"}
              className={`zf-btn ${statusFilter === st ? "zf-btn-primary" : ""}`}
              style={{ fontSize: "0.75rem", padding: "0.22rem 0.58rem" }}
              onClick={() => setStatusFilter(st)}
            >
              {st || "全部"}
            </button>
          ))}
        </div>
        <button className="zf-btn zf-btn-primary" onClick={() => setShowCreate((v) => !v)}>
          <IconPlus size={13} /> 录入待分诊项
        </button>
      </div>

      {showCreate && (
        <div className="zf-card" style={{ display: "grid", gap: "0.5rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "2fr 140px 1fr", gap: 8 }}>
            <input
              className="zf-input"
              placeholder="输入外部工单 / 缺陷反馈 / 灵感标题…"
              value={newTitle}
              onChange={(e) => setNewTitle(e.target.value)}
            />
            <input
              className="zf-input"
              placeholder="来源 (如 manual)"
              value={newSource}
              onChange={(e) => setNewSource(e.target.value)}
            />
            <select className="zf-select" value={newRepoId} onChange={(e) => setNewRepoId(e.target.value)}>
              <option value="">关联仓库 (可选)</option>
              {repositories.map((rp) => (
                <option key={rp.id} value={rp.id}>
                  {rp.name}
                </option>
              ))}
            </select>
          </div>
          <div style={{ display: "flex", gap: 8 }}>
            <textarea
              className="zf-textarea"
              rows={2}
              placeholder="补充现象、复现步骤或期望目标（保存后将自动生成优先级/工作流/去重建议）…"
              value={newDesc}
              onChange={(e) => setNewDesc(e.target.value)}
            />
            <button className="zf-btn zf-btn-primary" onClick={() => void handleCreate()}>
              提交分诊
            </button>
          </div>
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "minmax(260px, 0.9fr) 1.4fr", gap: "0.75rem", alignItems: "start" }}>
        <div className="zf-card" style={{ display: "grid", gap: 6, maxHeight: "68vh", overflowY: "auto" }}>
          <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
            共 {items.length} 条 · 支持 ↑ / ↓ 键快速切换
          </div>
          {items.length === 0 ? (
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)", padding: "1.2rem 0", textAlign: "center" }}>
              当前状态队列为空，主看板不受干扰。
            </div>
          ) : (
            items.map((it) => {
              const active = it.issue_id === selectedId;
              const dupCount = it.suggestions?.duplicate_candidates?.length ?? 0;
              return (
                <button
                  type="button"
                  key={it.issue_id}
                  onClick={() => setSelectedId(it.issue_id)}
                  style={{
                    textAlign: "left",
                    width: "100%",
                    padding: "0.58rem 0.7rem",
                    borderRadius: 8,
                    border: active ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
                    background: active ? "var(--accent-amber-soft)" : "var(--bg-subtle)",
                    color: "var(--text-primary)",
                    display: "grid",
                    gap: 4,
                    cursor: "pointer",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", gap: 6, alignItems: "center" }}>
                    <strong style={{ fontSize: "0.83rem", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                      #{it.seq_num} {it.title}
                    </strong>
                    <span className="zf-badge" style={{ fontSize: "0.66rem", flexShrink: 0 }}>
                      {it.triage_status}
                    </span>
                  </div>
                  <div style={{ display: "flex", gap: 4, flexWrap: "wrap", fontSize: "0.69rem", color: "var(--text-muted)" }}>
                    <span>来源: {it.source}</span>
                    {it.suggestions?.suggested_priority && (
                      <span className="zf-badge" style={{ fontSize: "0.64rem" }}>
                        建议 {it.suggestions.suggested_priority}
                      </span>
                    )}
                    {dupCount > 0 && (
                      <span
                        className="zf-badge"
                        style={{ fontSize: "0.64rem", color: "var(--status-warning)", borderColor: "var(--status-warning)" }}
                      >
                        疑似重复 {dupCount}
                      </span>
                    )}
                  </div>
                </button>
              );
            })
          )}
        </div>

        <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
          {!selected ? (
            <div style={{ color: "var(--text-muted)", fontSize: "0.85rem", padding: "2rem 0", textAlign: "center" }}>
              从左侧选择一条分诊记录进行审阅、去重与派发。
            </div>
          ) : (
            <>
              <div style={{ display: "flex", justifyContent: "space-between", gap: 8, flexWrap: "wrap", alignItems: "flex-start" }}>
                <div style={{ display: "grid", gap: 4 }}>
                  <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                    <span className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>#{selected.seq_num}</span>
                    <span className="zf-badge">{selected.triage_status}</span>
                    <span className="zf-badge">来源: {selected.source}</span>
                    {selected.snoozed_until && (
                      <span className="zf-badge">延后至 {new Date(selected.snoozed_until).toLocaleString()}</span>
                    )}
                  </div>
                  <h3 style={{ margin: 0, fontSize: "1rem" }}>{selected.title}</h3>
                </div>
                <button className="zf-btn zf-btn-danger" onClick={() => void handleDelete(selected)}>
                  <IconTrash size={13} />
                </button>
              </div>

              <div style={{ padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)", fontSize: "0.84rem" }}>
                <RichMarkdown text={selected.description || "*无补充描述*"} />
              </div>

              {selected.suggestions && (
                <div
                  style={{
                    padding: "0.7rem",
                    borderRadius: 8,
                    border: "1px solid var(--border-strong)",
                    background: "var(--bg-canvas)",
                    display: "grid",
                    gap: "0.55rem",
                    fontSize: "0.79rem",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                    <strong>离线启发式分诊建议（需人工确认）</strong>
                    <span className="zf-badge">置信度 {Math.round((selected.suggestions.confidence || 0) * 100)}%</span>
                  </div>
                  <div style={{ color: "var(--text-secondary)", lineHeight: 1.5 }}>{selected.suggestions.rationale}</div>

                  {selected.suggestions.suggested_labels && selected.suggestions.suggested_labels.length > 0 && (
                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      {selected.suggestions.suggested_labels.map((lb) => (
                        <span key={lb} className="zf-badge" style={{ fontSize: "0.68rem" }}>
                          {lb}
                        </span>
                      ))}
                    </div>
                  )}

                  {selected.suggestions.suggested_priority &&
                    !ignoredSuggestions[`${selected.issue_id}:prio`] && (
                      <div
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 8,
                          padding: "0.4rem 0.55rem",
                          borderRadius: 6,
                          background: "var(--bg-subtle)",
                          flexWrap: "wrap",
                        }}
                      >
                        <span>
                          建议优先级：<strong>{selected.suggestions.suggested_priority}</strong>
                          {selected.suggestions.priority_reason ? ` · ${selected.suggestions.priority_reason}` : ""}
                        </span>
                        <div style={{ display: "flex", gap: 4 }}>
                          <button
                            type="button"
                            className={`zf-btn ${appliedPriority[selected.issue_id] === selected.suggestions.suggested_priority ? "zf-btn-primary" : ""}`}
                            style={{ fontSize: "0.72rem", padding: "0.15rem 0.5rem" }}
                            onClick={() =>
                              setAppliedPriority((m) => ({
                                ...m,
                                [selected.issue_id]: selected.suggestions.suggested_priority!,
                              }))
                            }
                          >
                            {appliedPriority[selected.issue_id] === selected.suggestions.suggested_priority ? "已采纳 ✓" : "采纳"}
                          </button>
                          <button
                            type="button"
                            className="zf-btn"
                            style={{ fontSize: "0.72rem", padding: "0.15rem 0.5rem" }}
                            onClick={() =>
                              setIgnoredSuggestions((m) => ({ ...m, [`${selected.issue_id}:prio`]: true }))
                            }
                          >
                            忽略
                          </button>
                        </div>
                      </div>
                    )}

                  {selected.suggestions.suggested_workflow_id &&
                    !ignoredSuggestions[`${selected.issue_id}:wf`] && (
                      <div
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 8,
                          padding: "0.4rem 0.55rem",
                          borderRadius: 6,
                          background: "var(--bg-subtle)",
                          flexWrap: "wrap",
                        }}
                      >
                        <span>
                          建议工作流：
                          <strong>
                            {selected.suggestions.suggested_workflow_name ||
                              workflows.find((w) => w.id === selected.suggestions.suggested_workflow_id)?.name ||
                              selected.suggestions.suggested_workflow_id}
                          </strong>
                          {selected.suggestions.workflow_reason ? ` · ${selected.suggestions.workflow_reason}` : ""}
                        </span>
                        <div style={{ display: "flex", gap: 4 }}>
                          <button
                            type="button"
                            className={`zf-btn ${appliedWorkflow[selected.issue_id] === selected.suggestions.suggested_workflow_id ? "zf-btn-primary" : ""}`}
                            style={{ fontSize: "0.72rem", padding: "0.15rem 0.5rem" }}
                            onClick={() =>
                              setAppliedWorkflow((m) => ({
                                ...m,
                                [selected.issue_id]: selected.suggestions.suggested_workflow_id!,
                              }))
                            }
                          >
                            {appliedWorkflow[selected.issue_id] === selected.suggestions.suggested_workflow_id ? "已采纳 ✓" : "采纳"}
                          </button>
                          <button
                            type="button"
                            className="zf-btn"
                            style={{ fontSize: "0.72rem", padding: "0.15rem 0.5rem" }}
                            onClick={() =>
                              setIgnoredSuggestions((m) => ({ ...m, [`${selected.issue_id}:wf`]: true }))
                            }
                          >
                            忽略
                          </button>
                        </div>
                      </div>
                    )}

                  {(selected.suggestions.duplicate_candidates?.length ?? 0) > 0 && (
                    <div style={{ display: "grid", gap: 4 }}>
                      <strong>疑似重复工作项：</strong>
                      {selected.suggestions.duplicate_candidates!.map((dup) => (
                        <div
                          key={dup.issue_id}
                          style={{
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            gap: 8,
                            padding: "0.38rem 0.55rem",
                            borderRadius: 6,
                            background: "var(--bg-subtle)",
                            flexWrap: "wrap",
                          }}
                        >
                          <span>
                            <code>#{dup.seq_num}</code> {dup.title}{" "}
                            <span style={{ color: "var(--text-muted)" }}>
                              ({dup.status} · 相似度 {Math.round(dup.score * 100)}% · {dup.reason})
                            </span>
                          </span>
                          <button
                            type="button"
                            className="zf-btn"
                            disabled={busyId === selected.issue_id}
                            style={{ fontSize: "0.72rem", padding: "0.15rem 0.5rem" }}
                            onClick={() =>
                              void decide(
                                selected,
                                { action: "duplicate", duplicate_of_issue_id: dup.issue_id },
                                `已标记为 #${dup.seq_num} 的重复项`,
                              )
                            }
                          >
                            标记重复
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                {selected.triage_status === "pending" || selected.triage_status === "snoozed" ? (
                  <>
                    <button
                      className="zf-btn zf-btn-primary"
                      disabled={busyId === selected.issue_id}
                      onClick={() =>
                        void decide(selected, { action: "accept", target_status: "todo" }, "已采纳进入 Todo")
                      }
                    >
                      <IconCheck size={13} /> 采纳进待办 (todo)
                    </button>
                    <button
                      className="zf-btn"
                      disabled={busyId === selected.issue_id}
                      onClick={() =>
                        void decide(selected, { action: "accept", target_status: "backlog" }, "已采纳进入 Backlog")
                      }
                    >
                      采纳进需求池 (backlog)
                    </button>
                    <button
                      className="zf-btn"
                      disabled={busyId === selected.issue_id}
                      onClick={() =>
                        void decide(
                          selected,
                          { action: "accept", target_status: "todo", dispatch_now: true },
                          "已采纳并触发派发",
                        )
                      }
                    >
                      采纳并立即派发 Run
                    </button>
                    <button
                      className="zf-btn"
                      disabled={busyId === selected.issue_id}
                      onClick={() =>
                        void decide(selected, { action: "snooze", snoozed_until: snooze24hIso() }, "已延后 24 小时")
                      }
                    >
                      延后 24h
                    </button>
                    <button
                      className="zf-btn zf-btn-danger"
                      style={{ marginLeft: "auto" }}
                      disabled={busyId === selected.issue_id}
                      onClick={() => void decide(selected, { action: "decline" }, "已拒绝并移出队列")}
                    >
                      拒绝
                    </button>
                  </>
                ) : (
                  <button
                    className="zf-btn"
                    disabled={busyId === selected.issue_id}
                    onClick={() => void decide(selected, { action: "reopen" }, "已重新打开回 pending 队列")}
                  >
                    重新放回分诊队列
                  </button>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
