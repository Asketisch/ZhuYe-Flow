import { useEffect, useMemo, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { BacklinksPanel } from "../components/issues/BacklinksPanel";
import { IssueCollabPanel } from "../components/issues/IssueCollabPanel";
import { PmCyclesModulesPanel } from "../components/issues/PmCyclesModulesPanel";
import { StructuredQuestionCard } from "../components/issues/StructuredQuestionCard";
import { TriagePanel } from "../components/issues/TriagePanel";
import { RichMarkdown } from "../components/ui/RichMarkdown";
import { IconCheck, IconPlus, IconSearch, IconSparkles, IconTrash, IconX } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type {
  IssueCommentRecord,
  IssueRecord,
  ProjectMember,
  RepositoryRecord,
  WorkflowRecord,
} from "../types/flow";
import type { MrDeliveryItem } from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  repositories: RepositoryRecord[];
  initialViewMode?: { mode: "list" | "kanban" | "triage" | "cycles"; nonce: number } | null;
  projectEventSeq?: number;
  onOpenRun: (runId: string) => void;
}

const DB_STATUSES = ["backlog", "todo", "in_progress", "in_review", "blocked", "done", "cancelled"] as const;
const KANBAN_COLS = ["todo", "in_progress", "in_review", "blocked", "done"] as const;
const PRIORITIES = ["low", "medium", "high", "urgent"] as const;

const CLARIFY_PRESETS = [
  "拆解工程边界、输入输出契约与异常降级策略",
  "补充单元测试、集成验证方案与可观测性门禁标准",
  "排查权限校验、敏感凭据隔离与幂等性边界",
];

const PRIORITY_COLOR: Record<string, string> = {
  urgent: "var(--status-danger)",
  high: "var(--status-warning)",
  medium: "var(--accent-amber)",
  low: "var(--text-muted)",
};

export function IssuesPage({
  dict,
  activeProjectId,
  workflows,
  repositories,
  initialViewMode,
  projectEventSeq = 0,
  onOpenRun,
}: Props) {
  const ui = useUiFeedback();
  const [issues, setIssues] = useState<IssueRecord[]>([]);
  const [members, setMembers] = useState<ProjectMember[]>([]);
  const [mrs, setMrs] = useState<MrDeliveryItem[]>([]);
  const [pendingTriageCount, setPendingTriageCount] = useState(0);

  const [viewMode, setViewMode] = useState<"list" | "kanban" | "triage" | "cycles">(
    initialViewMode?.mode ?? "list",
  );
  useEffect(() => {
    if (initialViewMode?.mode) {
      setViewMode(initialViewMode.mode);
    }
  }, [initialViewMode?.nonce, initialViewMode?.mode]);
  const [statusFilter, setStatusFilter] = useState("");
  const [priorityFilter, setPriorityFilter] = useState("");
  const [searchQ, setSearchQ] = useState("");
  const [selectedIds, setSelectedIds] = useState<Record<string, boolean>>({});
  const [bulkStatus, setBulkStatus] = useState("in_progress");

  const [drawerIssueId, setDrawerIssueId] = useState<string | null>(null);
  const [drawerTab, setDrawerTab] = useState<"overview" | "clarify" | "delivery">("overview");
  const [comments, setComments] = useState<IssueCommentRecord[]>([]);

  const [editDraft, setEditDraft] = useState<Partial<IssueRecord>>({});
  const [descPreview, setDescPreview] = useState(false);

  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState("medium");
  const [wfId, setWfId] = useState("");
  const [repoId, setRepoId] = useState("");
  const [baseBranch, setBaseBranch] = useState("main");

  const [clarifyQuestion, setClarifyQuestion] = useState(CLARIFY_PRESETS[0]);
  const [applyToDesc, setApplyToDesc] = useState(true);
  const [commentBody, setCommentBody] = useState("");
  const [showQuestionBuilder, setShowQuestionBuilder] = useState(false);
  const [qTitle, setQTitle] = useState("派发前关键约束确认");
  const [qPrompt, setQPrompt] = useState("请确认本次改动的目标范围");
  const [qOptionsRaw, setQOptionsRaw] = useState("最小修复, 含重构优化, 仅补文档与测试");

  const [mrUrlInput, setMrUrlInput] = useState("");
  const [mrTitleInput, setMrTitleInput] = useState("");
  const [mrSourceBranch, setMrSourceBranch] = useState("");
  const [mrTargetBranch, setMrTargetBranch] = useState("main");

  async function loadIssues() {
    if (!activeProjectId) {
      setIssues([]);
      setMembers([]);
      setMrs([]);
      setPendingTriageCount(0);
      return;
    }
    try {
      const [res, mrRes, memRes, triageRes] = await Promise.all([
        flowApi.listIssues(activeProjectId, statusFilter || undefined),
        flowExtApi.listMrs(activeProjectId).catch(() => ({ items: [] })),
        flowApi.listMembers(activeProjectId).catch(() => ({ items: [] })),
        flowExtApi.listTriage(activeProjectId, "pending").catch(() => ({ items: [] })),
      ]);
      setIssues(res.items || []);
      setMrs(mrRes.items || []);
      setMembers(memRes.items || []);
      setPendingTriageCount((triageRes.items || []).length);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadIssues();
  }, [activeProjectId, statusFilter]);

  const drawerIssue = useMemo(
    () => issues.find((i) => i.id === drawerIssueId) ?? null,
    [issues, drawerIssueId],
  );

  useEffect(() => {
    if (!drawerIssueId) {
      setComments([]);
      return;
    }
    void flowApi
      .getIssue(drawerIssueId)
      .then((d) => {
        setComments(d.comments || []);
        setEditDraft({
          title: d.issue.title,
          description: d.issue.description,
          priority: d.issue.priority,
          status: d.issue.status,
          workflow_id: d.issue.workflow_id || "",
          repository_id: d.issue.repository_id || "",
          base_branch: d.issue.base_branch || "main",
          assignee_id: d.issue.assignee_id || "",
          delivery_url: d.issue.delivery_url || "",
        });
      })
      .catch(() => setComments([]));
  }, [drawerIssueId]);

  const filteredIssues = useMemo(() => {
    const q = searchQ.trim().toLowerCase();
    return issues.filter((it) => {
      if (priorityFilter && it.priority !== priorityFilter) return false;
      if (!q) return true;
      return (
        it.title.toLowerCase().includes(q) ||
        it.description.toLowerCase().includes(q) ||
        `#${it.seq_num}`.includes(q)
      );
    });
  }, [issues, priorityFilter, searchQ]);

  const checkedList = useMemo(
    () => filteredIssues.filter((i) => selectedIds[i.id]),
    [filteredIssues, selectedIds],
  );

  async function handleCreate() {
    if (!activeProjectId || !title.trim()) return;
    try {
      await flowApi.createIssue(activeProjectId, {
        title: title.trim(),
        description: description.trim(),
        priority,
        workflow_id: wfId || null,
        repository_id: repoId || null,
        base_branch: baseBranch.trim() || null,
      });
      setTitle("");
      setDescription("");
      ui.success("已新建需求工作项");
      await loadIssues();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleSaveEdit() {
    if (!drawerIssue) return;
    try {
      await flowApi.updateIssue(drawerIssue.id, {
        title: editDraft.title?.trim() || undefined,
        description: editDraft.description,
        priority: editDraft.priority,
        status: editDraft.status,
        workflow_id: editDraft.workflow_id ? editDraft.workflow_id : null,
        repository_id: editDraft.repository_id ? editDraft.repository_id : null,
        base_branch: editDraft.base_branch?.trim() || null,
        assignee_id: editDraft.assignee_id ? editDraft.assignee_id : null,
        delivery_url: editDraft.delivery_url?.trim() || null,
      });
      ui.success("需求详情已更新");
      await loadIssues();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDispatch(issue: IssueRecord) {
    try {
      const res = await flowApi.dispatchIssue(issue.id, {
        workflow_id: issue.workflow_id || wfId || undefined,
        repository_id: issue.repository_id || repoId || undefined,
        base_branch: issue.base_branch || baseBranch || undefined,
      });
      ui.success(`已派发工作流 Run ${res.run.id.slice(0, 8)}`);
      await loadIssues();
      onOpenRun(res.run.id);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleBulkStatus() {
    if (checkedList.length === 0) return;
    try {
      await Promise.all(
        checkedList.map((iss) => flowApi.updateIssue(iss.id, { status: bulkStatus })),
      );
      setSelectedIds({});
      ui.success(`已批量流转 ${checkedList.length} 条需求为 ${bulkStatus}`);
      await loadIssues();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteIssue(issue: IssueRecord) {
    const ok = await ui.confirm({
      title: "删除需求工作项",
      message: `确定永久删除 #${issue.seq_num} ${issue.title}？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowApi.deleteIssue(issue.id);
      if (drawerIssueId === issue.id) setDrawerIssueId(null);
      ui.success("需求已删除");
      await loadIssues();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  if (!activeProjectId) {
    return <div className="zf-card" style={{ color: "var(--text-muted)" }}>{dict.noProjectSelected}</div>;
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      {/* 新建需求表单 */}
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
          <strong>新建需求工作项 (Issue)</strong>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            <button className={`zf-btn ${viewMode === "list" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("list")}>
              {dict.viewTable}
            </button>
            <button className={`zf-btn ${viewMode === "kanban" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("kanban")}>
              {dict.viewKanban}
            </button>
            <button className={`zf-btn ${viewMode === "triage" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("triage")}>
              {dict.viewTriage}
              {pendingTriageCount > 0 ? ` (${pendingTriageCount})` : ""}
            </button>
            <button className={`zf-btn ${viewMode === "cycles" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("cycles")}>
              {dict.viewCycles}
            </button>
          </div>
        </div>
        {viewMode !== "triage" && viewMode !== "cycles" && (
          <>
            <div style={{ display: "grid", gridTemplateColumns: "2fr 120px 1fr 1fr 110px", gap: "0.5rem" }}>
              <input className="zf-input" placeholder="需求标题..." value={title} onChange={(e) => setTitle(e.target.value)} />
              <select className="zf-select" value={priority} onChange={(e) => setPriority(e.target.value)}>
                {PRIORITIES.map((p) => (
                  <option key={p} value={p}>{p}</option>
                ))}
              </select>
              <select className="zf-select" value={wfId} onChange={(e) => setWfId(e.target.value)}>
                <option value="">默认工作流 (可选)</option>
                {workflows.map((w) => (
                  <option key={w.id} value={w.id}>{w.name}</option>
                ))}
              </select>
              <select className="zf-select" value={repoId} onChange={(e) => setRepoId(e.target.value)}>
                <option value="">目标 Git 仓库 (可选)</option>
                {repositories.map((rp) => (
                  <option key={rp.id} value={rp.id}>{rp.name}</option>
                ))}
              </select>
              <input className="zf-input" placeholder="base" value={baseBranch} onChange={(e) => setBaseBranch(e.target.value)} />
            </div>
            <div style={{ display: "flex", gap: "0.5rem" }}>
              <textarea className="zf-textarea" rows={2} placeholder="需求背景、验收标准与约束..." value={description} onChange={(e) => setDescription(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => void handleCreate()}>
                <IconPlus size={14} /> 创建需求
              </button>
            </div>
          </>
        )}
      </div>

      {viewMode === "triage" && (
        <TriagePanel
          projectId={activeProjectId}
          workflows={workflows}
          repositories={repositories}
          refreshKey={projectEventSeq}
          onPendingCountChange={setPendingTriageCount}
          onAccepted={() => void loadIssues()}
          onOpenRun={onOpenRun}
        />
      )}

      {viewMode === "cycles" && <PmCyclesModulesPanel projectId={activeProjectId} />}

      {/* 过滤、搜索与批量工具栏 */}
      {viewMode !== "triage" && viewMode !== "cycles" && (
      <div className="zf-card" style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 4, width: 220 }}>
          <IconSearch size={14} />
          <input
            className="zf-input"
            placeholder="搜索标题 / #编号..."
            value={searchQ}
            onChange={(e) => setSearchQ(e.target.value)}
          />
        </div>
        <select className="zf-select" style={{ width: 120 }} value={priorityFilter} onChange={(e) => setPriorityFilter(e.target.value)}>
          <option value="">全部优先级</option>
          {PRIORITIES.map((p) => (
            <option key={p} value={p}>{p}</option>
          ))}
        </select>
        {["", ...DB_STATUSES].map((st) => (
          <button
            key={st || "all"}
            className={`zf-btn ${statusFilter === st ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.26rem 0.6rem", fontSize: "0.76rem" }}
            onClick={() => setStatusFilter(st)}
          >
            {st || "全部"}
          </button>
        ))}

        {checkedList.length > 0 && (
          <div style={{ marginLeft: "auto", display: "flex", gap: 6, alignItems: "center" }}>
            <span className="zf-badge">已选 {checkedList.length}</span>
            <select className="zf-select" style={{ width: 125 }} value={bulkStatus} onChange={(e) => setBulkStatus(e.target.value)}>
              {DB_STATUSES.map((s) => (
                <option key={s} value={s}>{s}</option>
              ))}
            </select>
            <button className="zf-btn zf-btn-primary" style={{ fontSize: "0.76rem" }} onClick={() => void handleBulkStatus()}>
              批量变更状态
            </button>
          </div>
        )}
      </div>
      )}

      {/* 列表视图 */}
      {viewMode === "list" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.45rem" }}>
          {filteredIssues.length === 0 && (
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)", padding: "1rem 0" }}>
              当前过滤条件下暂无需求工作项。
            </div>
          )}
          {filteredIssues.map((iss) => (
            <div
              key={iss.id}
              onClick={() => setDrawerIssueId(iss.id)}
              style={{
                padding: "0.65rem 0.8rem",
                borderRadius: 8,
                cursor: "pointer",
                border: drawerIssueId === iss.id ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: "0.6rem",
                flexWrap: "wrap",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0, flex: "1 1 280px" }}>
                <input
                  type="checkbox"
                  checked={Boolean(selectedIds[iss.id])}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => setSelectedIds((p) => ({ ...p, [iss.id]: e.target.checked }))}
                />
                <div style={{ minWidth: 0 }}>
                  <div style={{ display: "flex", gap: "0.45rem", alignItems: "center", flexWrap: "wrap" }}>
                    <span className="zf-badge">#{iss.seq_num}</span>
                    <strong style={{ fontSize: "0.9rem" }}>{iss.title}</strong>
                    <span className="zf-badge" style={{ borderColor: PRIORITY_COLOR[iss.priority], color: PRIORITY_COLOR[iss.priority] }}>
                      {iss.priority}
                    </span>
                    <span className="zf-badge">{iss.status}</span>
                  </div>
                  {iss.description && (
                    <div style={{ fontSize: "0.77rem", color: "var(--text-muted)", marginTop: 3, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", maxWidth: 620 }}>
                      {iss.description}
                    </div>
                  )}
                </div>
              </div>

              <div style={{ display: "flex", gap: "0.45rem", alignItems: "center" }} onClick={(e) => e.stopPropagation()}>
                <select
                  className="zf-select"
                  style={{ width: 122 }}
                  value={iss.status}
                  onChange={(e) =>
                    void flowApi
                      .updateIssue(iss.id, { status: e.target.value })
                      .then(() => loadIssues())
                      .catch((err) => ui.error(String(err)))
                  }
                >
                  {DB_STATUSES.map((s) => (
                    <option key={s} value={s}>{s}</option>
                  ))}
                </select>
                <button className="zf-btn zf-btn-primary" onClick={() => void handleDispatch(iss)}>
                  {dict.dispatchIssue}
                </button>
                {iss.latest_run_id && (
                  <button className="zf-btn" onClick={() => onOpenRun(iss.latest_run_id!)}>
                    Run →
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      )}

      {/* 看板视图 */}
      {viewMode === "kanban" && (
        <div className="zf-kanban">
          {KANBAN_COLS.map((col) => {
            const colIssues = filteredIssues.filter((i) => i.status === col || (col === "todo" && i.status === "backlog"));
            return (
              <div key={col} className="zf-kanban-col">
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", paddingBottom: 4 }}>
                  <strong style={{ fontSize: "0.82rem", textTransform: "uppercase" }}>{col}</strong>
                  <span className="zf-badge">{colIssues.length}</span>
                </div>
                {colIssues.map((iss) => (
                  <div
                    key={iss.id}
                    className="zf-card"
                    style={{ padding: "0.65rem", cursor: "pointer", display: "grid", gap: 6 }}
                    onClick={() => setDrawerIssueId(iss.id)}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.74rem" }}>
                      <span>#{iss.seq_num}</span>
                      <span style={{ color: PRIORITY_COLOR[iss.priority], fontWeight: 600 }}>{iss.priority}</span>
                    </div>
                    <div style={{ fontWeight: 600, fontSize: "0.84rem" }}>{iss.title}</div>
                    <div style={{ display: "flex", gap: 4, justifyContent: "space-between" }} onClick={(e) => e.stopPropagation()}>
                      <button className="zf-btn" style={{ padding: "0.18rem 0.45rem", fontSize: "0.72rem" }} onClick={() => void handleDispatch(iss)}>
                        派发
                      </button>
                      {iss.latest_run_id && (
                        <button className="zf-btn" style={{ padding: "0.18rem 0.45rem", fontSize: "0.72rem" }} onClick={() => onOpenRun(iss.latest_run_id!)}>
                          Run →
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            );
          })}
        </div>
      )}

      {/* 右侧滑出需求详情抽屉 */}
      {drawerIssue && (
        <div className="zf-drawer-backdrop" onClick={() => setDrawerIssueId(null)}>
          <div className="zf-drawer" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
              <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                <span className="zf-badge">#{drawerIssue.seq_num}</span>
                <strong style={{ fontSize: "1rem" }}>{drawerIssue.title}</strong>
              </div>
              <div style={{ display: "flex", gap: 6 }}>
                <button className="zf-btn zf-btn-primary" onClick={() => void handleDispatch(drawerIssue)}>
                  {dict.dispatchIssue}
                </button>
                <button className="zf-btn" onClick={() => setDrawerIssueId(null)}>
                  <IconX size={14} />
                </button>
              </div>
            </div>

            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <button className={`zf-btn ${drawerTab === "overview" ? "zf-btn-primary" : ""}`} onClick={() => setDrawerTab("overview")}>
                详情与编辑
              </button>
              <button className={`zf-btn ${drawerTab === "clarify" ? "zf-btn-primary" : ""}`} onClick={() => setDrawerTab("clarify")}>
                AI 澄清与评论 ({comments.length})
              </button>
              <button className={`zf-btn ${drawerTab === "delivery" ? "zf-btn-primary" : ""}`} onClick={() => setDrawerTab("delivery")}>
                MR 交付追踪 ({mrs.filter((m) => m.issue_id === drawerIssue.id).length})
              </button>
            </div>

            {drawerTab === "overview" && (
              <div style={{ display: "grid", gap: "0.65rem" }}>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>标题</span>
                  <input className="zf-input" value={editDraft.title || ""} onChange={(e) => setEditDraft((p) => ({ ...p, title: e.target.value }))} />
                </label>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                  <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                    <span>状态</span>
                    <select className="zf-select" value={editDraft.status || "todo"} onChange={(e) => setEditDraft((p) => ({ ...p, status: e.target.value }))}>
                      {DB_STATUSES.map((s) => (
                        <option key={s} value={s}>{s}</option>
                      ))}
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                    <span>优先级</span>
                    <select className="zf-select" value={editDraft.priority || "medium"} onChange={(e) => setEditDraft((p) => ({ ...p, priority: e.target.value }))}>
                      {PRIORITIES.map((s) => (
                        <option key={s} value={s}>{s}</option>
                      ))}
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                    <span>负责人 (Assignee)</span>
                    <select className="zf-select" value={editDraft.assignee_id || ""} onChange={(e) => setEditDraft((p) => ({ ...p, assignee_id: e.target.value }))}>
                      <option value="">未指派</option>
                      {members.map((m) => (
                        <option key={m.user_id} value={m.user_id}>{m.display_name}</option>
                      ))}
                    </select>
                  </label>
                </div>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 110px", gap: 8 }}>
                  <select className="zf-select" value={editDraft.workflow_id || ""} onChange={(e) => setEditDraft((p) => ({ ...p, workflow_id: e.target.value }))}>
                    <option value="">关联工作流</option>
                    {workflows.map((w) => (
                      <option key={w.id} value={w.id}>{w.name}</option>
                    ))}
                  </select>
                  <select className="zf-select" value={editDraft.repository_id || ""} onChange={(e) => setEditDraft((p) => ({ ...p, repository_id: e.target.value }))}>
                    <option value="">目标仓库</option>
                    {repositories.map((rp) => (
                      <option key={rp.id} value={rp.id}>{rp.name}</option>
                    ))}
                  </select>
                  <input className="zf-input" placeholder="base" value={editDraft.base_branch || "main"} onChange={(e) => setEditDraft((p) => ({ ...p, base_branch: e.target.value }))} />
                </div>

                <div>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 4 }}>
                    <span style={{ fontSize: "0.78rem" }}>详细描述 (Markdown)</span>
                    <button className="zf-btn" style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }} onClick={() => setDescPreview((v) => !v)}>
                      {descPreview ? "编辑" : "预览"}
                    </button>
                  </div>
                  {descPreview ? (
                    <div className="zf-card" style={{ background: "var(--bg-subtle)" }}>
                      <RichMarkdown text={editDraft.description || "*无描述*"} />
                    </div>
                  ) : (
                    <textarea
                      className="zf-textarea"
                      rows={6}
                      value={editDraft.description || ""}
                      onChange={(e) => setEditDraft((p) => ({ ...p, description: e.target.value }))}
                    />
                  )}
                </div>

                <div style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
                  <div style={{ display: "flex", gap: 6 }}>
                    <button className="zf-btn zf-btn-primary" onClick={() => void handleSaveEdit()}>
                      <IconCheck size={13} /> 保存修改
                    </button>
                    <button
                      className="zf-btn"
                      onClick={() =>
                        void (drawerIssue.status === "done"
                          ? flowExtApi.reopenIssue(drawerIssue.id)
                          : flowExtApi.closeIssue(drawerIssue.id)
                        )
                          .then(() => loadIssues())
                          .then(() => ui.success("状态已切换"))
                          .catch((e) => ui.error(String(e)))
                      }
                    >
                      {drawerIssue.status === "done" ? "重新打开" : "标记完成关闭"}
                    </button>
                  </div>
                  <button className="zf-btn zf-btn-danger" onClick={() => void handleDeleteIssue(drawerIssue)}>
                    <IconTrash size={13} /> 删除
                  </button>
                </div>
              </div>
            )}

            {drawerTab === "clarify" && (
              <div style={{ display: "grid", gap: "0.65rem" }}>
                <div className="zf-card" style={{ background: "var(--bg-subtle)", display: "grid", gap: 8 }}>
                  <strong style={{ fontSize: "0.84rem" }}>结构化 AI 需求澄清</strong>
                  <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                    {CLARIFY_PRESETS.map((p, i) => (
                      <button
                        key={i}
                        className="zf-btn"
                        style={{ fontSize: "0.73rem", padding: "0.2rem 0.5rem" }}
                        onClick={() => setClarifyQuestion(p)}
                      >
                        模板 {i + 1}
                      </button>
                    ))}
                  </div>
                  <input className="zf-input" value={clarifyQuestion} onChange={(e) => setClarifyQuestion(e.target.value)} />
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem" }}>
                      <input type="checkbox" checked={applyToDesc} onChange={(e) => setApplyToDesc(e.target.checked)} />
                      追加澄清摘要到需求描述
                    </label>
                    <button
                      className="zf-btn zf-btn-primary"
                      onClick={() =>
                        void flowExtApi
                          .clarifyIssue(drawerIssue.id, clarifyQuestion, applyToDesc)
                          .then(() => flowApi.getIssue(drawerIssue.id))
                          .then((d) => {
                            setComments(d.comments || []);
                            setEditDraft((prev) => ({ ...prev, description: d.issue.description }));
                            return loadIssues();
                          })
                          .then(() => ui.success("已生成需求澄清建议"))
                          .catch((e) => ui.error(String(e)))
                      }
                    >
                      <IconSparkles size={13} /> 生成澄清建议
                    </button>
                  </div>
                </div>

                <div style={{ display: "grid", gap: 6, maxHeight: 360, overflowY: "auto" }}>
                  {comments.map((c) => (
                    <div key={c.id} className="zf-card" style={{ padding: "0.6rem", display: "grid", gap: 6 }}>
                      <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                        {new Date(c.created_at).toLocaleString()}
                      </div>
                      {c.question_json ? (
                        <StructuredQuestionCard
                          issueId={drawerIssue.id}
                          comment={c}
                          onAnswered={(updated) => {
                            setComments((prev) =>
                              prev.map((item) => (item.id === updated.id ? updated : item)),
                            );
                            ui.success("已记录结构化澄清答复");
                          }}
                          onError={(msg) => ui.error(msg)}
                        />
                      ) : (
                        <RichMarkdown text={c.body} />
                      )}
                    </div>
                  ))}
                </div>

                {showQuestionBuilder && (
                  <div className="zf-card" style={{ padding: "0.6rem", background: "var(--bg-subtle)", display: "grid", gap: 6, fontSize: "0.78rem" }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong>发起结构化澄清提问卡</strong>
                      <button type="button" className="zf-btn" style={{ padding: "0.1rem 0.4rem", fontSize: "0.72rem" }} onClick={() => setShowQuestionBuilder(false)}>
                        <IconX size={12} />
                      </button>
                    </div>
                    <input className="zf-input" placeholder="卡片标题" value={qTitle} onChange={(e) => setQTitle(e.target.value)} />
                    <input className="zf-input" placeholder="问题描述" value={qPrompt} onChange={(e) => setQPrompt(e.target.value)} />
                    <input
                      className="zf-input"
                      placeholder="选项（英文逗号分隔，如：最小修复, 含重构, 仅测试）"
                      value={qOptionsRaw}
                      onChange={(e) => setQOptionsRaw(e.target.value)}
                    />
                    <div style={{ display: "flex", justifyContent: "flex-end", gap: 6 }}>
                      <button
                        type="button"
                        className="zf-btn zf-btn-primary"
                        style={{ fontSize: "0.76rem" }}
                        onClick={() => {
                          const opts = qOptionsRaw
                            .split(",")
                            .map((s) => s.trim())
                            .filter(Boolean);
                          if (!qTitle.trim() || !qPrompt.trim() || opts.length === 0) {
                            ui.error("请填写卡片标题、问题与至少一个选项");
                            return;
                          }
                          void flowExtApi
                            .addIssueQuestionComment(drawerIssue.id, {
                              question: {
                                title: qTitle.trim(),
                                allow_other: true,
                                questions: [
                                  {
                                    id: "q1",
                                    label: qPrompt.trim(),
                                    kind: "single_select",
                                    required: true,
                                    options: opts,
                                  },
                                ],
                              },
                            })
                            .then(() => {
                              setShowQuestionBuilder(false);
                              ui.success("已发布结构化澄清提问卡");
                              return flowApi.getIssue(drawerIssue.id).then((d) => setComments(d.comments || []));
                            })
                            .catch((e) => ui.error(e instanceof Error ? e.message : String(e)));
                        }}
                      >
                        发布提问卡
                      </button>
                    </div>
                  </div>
                )}

                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <input
                    className="zf-input"
                    style={{ flex: "1 1 200px" }}
                    placeholder="添加协作评论..."
                    value={commentBody}
                    onChange={(e) => setCommentBody(e.target.value)}
                  />
                  <button
                    type="button"
                    className="zf-btn"
                    onClick={() => setShowQuestionBuilder((v) => !v)}
                  >
                    + 提问卡
                  </button>
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() => {
                      if (!commentBody.trim()) return;
                      void flowApi
                        .addIssueComment(drawerIssue.id, commentBody.trim())
                        .then(() => {
                          setCommentBody("");
                          return flowApi.getIssue(drawerIssue.id).then((d) => setComments(d.comments || []));
                        })
                        .catch((e) => ui.error(String(e)));
                    }}
                  >
                    评论
                  </button>
                </div>
              </div>
            )}

            {drawerTab === "delivery" && (
              <div style={{ display: "grid", gap: "0.65rem" }}>
                {drawerIssue.latest_run_id && (
                  <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span>最近关联 Run: <code>#{drawerIssue.latest_run_id.slice(0, 8)}</code></span>
                    <button className="zf-btn zf-btn-primary" onClick={() => onOpenRun(drawerIssue.latest_run_id!)}>
                      查看执行日志与 Diff →
                    </button>
                  </div>
                )}

                <div className="zf-card" style={{ display: "grid", gap: 6 }}>
                  <strong style={{ fontSize: "0.84rem" }}>登记 Merge Request / PR 交付链接</strong>
                  <input className="zf-input" placeholder="MR URL (https://...)" value={mrUrlInput} onChange={(e) => setMrUrlInput(e.target.value)} />
                  <input className="zf-input" placeholder="MR 标题 (默认使用需求标题)" value={mrTitleInput} onChange={(e) => setMrTitleInput(e.target.value)} />
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr auto", gap: 6 }}>
                    <input className="zf-input" placeholder="源分支 (e.g. feat/1)" value={mrSourceBranch} onChange={(e) => setMrSourceBranch(e.target.value)} />
                    <input className="zf-input" placeholder="目标分支 (main)" value={mrTargetBranch} onChange={(e) => setMrTargetBranch(e.target.value)} />
                    <button
                      className="zf-btn zf-btn-primary"
                      onClick={() => {
                        const rawUrl = mrUrlInput.trim();
                        if (!rawUrl) return;
                        if (!/^https?:\/\//i.test(rawUrl)) {
                          ui.error("MR URL 必须以 http:// 或 https:// 开头");
                          return;
                        }
                        void flowExtApi
                          .createMr(activeProjectId, {
                            issue_id: drawerIssue.id,
                            run_id: drawerIssue.latest_run_id || undefined,
                            mr_url: rawUrl,
                            title: mrTitleInput.trim() || drawerIssue.title,
                            source_branch: mrSourceBranch.trim() || undefined,
                            target_branch: mrTargetBranch.trim() || undefined,
                          })
                          .then(() => {
                            setMrUrlInput("");
                            setMrTitleInput("");
                            ui.success("已绑定 MR 交付单");
                            return loadIssues();
                          })
                          .catch((e) => ui.error(String(e)));
                      }}
                    >
                      绑定 MR
                    </button>
                  </div>
                </div>

                {mrs
                  .filter((m) => m.issue_id === drawerIssue.id)
                  .map((mr) => {
                    const safeMrUrl = /^https?:\/\//i.test(mr.mr_url.trim()) ? mr.mr_url.trim() : null;
                    return (
                    <div key={mr.id} className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <div>
                        {safeMrUrl ? (
                          <a href={safeMrUrl} target="_blank" rel="noopener noreferrer" style={{ color: "var(--accent-amber)", fontWeight: 600 }}>
                            {mr.title || mr.mr_url} ↗
                          </a>
                        ) : (
                          <span style={{ color: "var(--text-muted)", fontWeight: 600 }}>{mr.title || mr.mr_url}</span>
                        )}
                        <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>
                          {mr.source_branch || "?"} → {mr.target_branch || "main"} · 状态: {mr.status}
                        </div>
                      </div>
                      <select
                        className="zf-select"
                        style={{ width: 120 }}
                        value={mr.status}
                        onChange={(e) =>
                          void flowExtApi
                            .syncMrStatus(mr.id, e.target.value)
                            .then(() => loadIssues())
                            .catch((err) => ui.error(String(err)))
                        }
                      >
                        <option value="open">open</option>
                        <option value="merged">merged</option>
                        <option value="closed">closed</option>
                        <option value="conflict">conflict</option>
                      </select>
                    </div>
                  );
                  })}
              </div>
            )}
            <IssueCollabPanel projectId={activeProjectId} issueId={drawerIssue.id} />
            <BacklinksPanel
              projectId={activeProjectId}
              dstType="issue"
              dstId={String(drawerIssue.seq_num)}
              refreshKey={projectEventSeq}
            />
          </div>
        </div>
      )}
    </div>
  );
}
