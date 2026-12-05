import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import type { I18nDict } from "../i18n/translations";
import type { IssueCommentRecord, IssueRecord, RepositoryRecord, WorkflowRecord } from "../types/flow";
import type { MrDeliveryItem } from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  repositories: RepositoryRecord[];
  onOpenRun: (runId: string) => void;
}

const STATUS_OPTS = ["", "open", "in_progress", "in_review", "blocked", "done"];

export function IssuesPage({ dict, activeProjectId, workflows, repositories, onOpenRun }: Props) {
  const [issues, setIssues] = useState<IssueRecord[]>([]);
  const [statusFilter, setStatusFilter] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [comments, setComments] = useState<IssueCommentRecord[]>([]);
  const [mrs, setMrs] = useState<MrDeliveryItem[]>([]);
  const [mrUrlInput, setMrUrlInput] = useState("");

  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState("medium");
  const [wfId, setWfId] = useState("");
  const [repoId, setRepoId] = useState("");
  const [baseBranch, setBaseBranch] = useState("main");
  const [commentBody, setCommentBody] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function loadIssues() {
    if (!activeProjectId) {
      setIssues([]);
      return;
    }
    try {
      const [res, mrRes] = await Promise.all([
        flowApi.listIssues(activeProjectId, statusFilter || undefined),
        flowExtApi.listMrs(activeProjectId).catch(() => ({ items: [] })),
      ]);
      setIssues(res.items || []);
      setMrs(mrRes.items || []);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadIssues();
  }, [activeProjectId, statusFilter]);

  useEffect(() => {
    if (!selectedId) {
      setComments([]);
      return;
    }
    void flowApi
      .getIssue(selectedId)
      .then((d) => setComments(d.comments || []))
      .catch(() => setComments([]));
  }, [selectedId]);

  async function handleCreate() {
    if (!activeProjectId || !title.trim()) return;
    setMsg(null);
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
      setMsg("已新建需求工作项");
      await loadIssues();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDispatch(issue: IssueRecord) {
    setMsg(null);
    try {
      const res = await flowApi.dispatchIssue(issue.id, {
        workflow_id: issue.workflow_id || wfId || undefined,
        repository_id: issue.repository_id || repoId || undefined,
        base_branch: issue.base_branch || baseBranch || undefined,
      });
      onOpenRun(res.run.id);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleStatus(issueId: string, status: string) {
    try {
      await flowApi.updateIssue(issueId, { status });
      await loadIssues();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleAddComment() {
    if (!selectedId || !commentBody.trim()) return;
    try {
      await flowApi.addIssueComment(selectedId, commentBody.trim());
      setCommentBody("");
      const d = await flowApi.getIssue(selectedId);
      setComments(d.comments || []);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  const selected = issues.find((i) => i.id === selectedId) || null;

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      {!activeProjectId && (
        <div className="zf-card" style={{ color: "var(--status-warning)" }}>
          请先在顶部或总览页选择一个项目空间后再管理需求工作项。
        </div>
      )}
      {msg && <div className="zf-card" style={{ color: "var(--accent-amber)" }}>{msg}</div>}

      <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
        <strong>新建团队研发需求 / Issue</strong>
        <div style={{ display: "grid", gridTemplateColumns: "2fr 120px 1fr 1fr 120px auto", gap: "0.45rem" }}>
          <input className="zf-input" placeholder="需求标题 e.g. 支持 OAuth2 刷新令牌" value={title} onChange={(e) => setTitle(e.target.value)} />
          <select className="zf-select" value={priority} onChange={(e) => setPriority(e.target.value)}>
            <option value="high">P0 高优</option>
            <option value="medium">P1 正常</option>
            <option value="low">P2 低优</option>
          </select>
          <select className="zf-select" value={wfId} onChange={(e) => setWfId(e.target.value)}>
            <option value="">-- 默认 SOP 工作流 --</option>
            {workflows.map((w) => (
              <option key={w.id} value={w.id}>{w.name}</option>
            ))}
          </select>
          <select className="zf-select" value={repoId} onChange={(e) => setRepoId(e.target.value)}>
            <option value="">-- 关联代码仓库 --</option>
            {repositories.map((r) => (
              <option key={r.id} value={r.id}>{r.name}</option>
            ))}
          </select>
          <input className="zf-input" value={baseBranch} onChange={(e) => setBaseBranch(e.target.value)} placeholder="基准分支" />
          <button className="zf-btn zf-btn-primary" disabled={!activeProjectId} onClick={handleCreate}>创建</button>
        </div>
        <textarea className="zf-textarea" rows={2} placeholder="需求验收条件、上下文说明与边界描述..." value={description} onChange={(e) => setDescription(e.target.value)} />
      </section>

      <div style={{ display: "grid", gridTemplateColumns: selected ? "1.2fr 1fr" : "1fr", gap: "1rem", alignItems: "start" }}>
        <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
            <strong>项目需求队列 ({issues.length})</strong>
            <div style={{ display: "flex", gap: "0.3rem", flexWrap: "wrap" }}>
              {STATUS_OPTS.map((st) => (
                <button
                  key={st || "all"}
                  className={`zf-btn ${statusFilter === st ? "zf-btn-primary" : ""}`}
                  style={{ fontSize: "0.74rem", padding: "0.22rem 0.55rem" }}
                  onClick={() => setStatusFilter(st)}
                >
                  {st || "全部"}
                </button>
              ))}
            </div>
          </div>

          {issues.map((item) => (
            <div
              key={item.id}
              style={{
                padding: "0.65rem",
                borderRadius: "var(--radius-md)",
                border: `1px solid ${selectedId === item.id ? "var(--accent-amber)" : "var(--border-subtle)"}`,
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: "0.6rem",
                flexWrap: "wrap",
              }}
            >
              <div style={{ cursor: "pointer", flex: 1 }} onClick={() => setSelectedId(item.id)}>
                <div style={{ fontWeight: 600 }}>
                  #{item.seq_num} · {item.title} <span className="zf-badge">{item.priority}</span>{" "}
                  <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>{item.status}</span>
                </div>
                <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", marginTop: 2 }}>
                  {item.description.slice(0, 120) || "无详细描述"}
                </div>
              </div>
              <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                <select
                  className="zf-select"
                  style={{ width: 115, fontSize: "0.76rem", padding: "0.25rem 0.4rem" }}
                  value={item.status}
                  onChange={(e) => handleStatus(item.id, e.target.value)}
                >
                  {STATUS_OPTS.filter(Boolean).map((st) => (
                    <option key={st} value={st}>{st}</option>
                  ))}
                </select>
                <button className="zf-btn zf-btn-primary" onClick={() => handleDispatch(item)}>
                  {dict.dispatchIssue}
                </button>
                {item.latest_run_id && (
                  <button className="zf-btn" onClick={() => onOpenRun(item.latest_run_id!)}>
                    Run #{item.latest_run_id.slice(0, 8)}
                  </button>
                )}
              </div>
            </div>
          ))}
        </section>

        {selected && (
          <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: "0.35rem" }}>
              <strong>#{selected.seq_num} · {selected.title}</strong>
              <div style={{ display: "flex", gap: "0.35rem" }}>
                <button
                  className="zf-btn"
                  onClick={() =>
                    void flowExtApi.clarifyIssue(selected.id, "生成工程边界与验收标准", true).then(async () => {
                      setMsg("已完成 AI 需求澄清并写入评论与描述");
                      await loadIssues();
                      const d = await flowApi.getIssue(selected.id);
                      setComments(d.comments || []);
                    })
                  }
                >
                  AI 需求澄清
                </button>
                <button
                  className="zf-btn"
                  onClick={() =>
                    void (selected.status === "done"
                      ? flowExtApi.reopenIssue(selected.id)
                      : flowExtApi.closeIssue(selected.id)
                    ).then(loadIssues)
                  }
                >
                  {selected.status === "done" ? "重新打开" : "关闭完成"}
                </button>
                <button
                  className="zf-btn zf-btn-danger"
                  onClick={() => flowApi.deleteIssue(selected.id).then(() => { setSelectedId(null); void loadIssues(); })}
                >
                  删除
                </button>
              </div>
            </div>
            <div style={{ fontSize: "0.84rem", whiteSpace: "pre-wrap", color: "var(--text-muted)" }}>
              {selected.description || "（无正文）"}
            </div>
            {activeProjectId && (
              <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: "0.45rem", display: "grid", gap: "0.35rem" }}>
                <strong style={{ fontSize: "0.82rem" }}>关联 PR/MR 交付追踪 ({mrs.filter((m) => m.issue_id === selected.id).length})</strong>
                {mrs
                  .filter((m) => m.issue_id === selected.id)
                  .map((m) => (
                    <div key={m.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem", alignItems: "center" }}>
                      <a href={m.mr_url} target="_blank" rel="noreferrer">{m.title || m.mr_url}</a>
                      <div style={{ display: "flex", gap: "0.3rem" }}>
                        <span className="zf-badge">{m.status}</span>
                        {m.status !== "merged" && (
                          <button className="zf-btn" style={{ padding: "0.1rem 0.4rem", fontSize: "0.72rem" }} onClick={() => void flowExtApi.syncMrStatus(m.id, "merged").then(loadIssues)}>
                            标记已合并
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                <div style={{ display: "flex", gap: "0.35rem" }}>
                  <input className="zf-input" placeholder="关联 MR/PR URL..." value={mrUrlInput} onChange={(e) => setMrUrlInput(e.target.value)} />
                  <button
                    className="zf-btn"
                    onClick={() =>
                      mrUrlInput.trim() &&
                      void flowExtApi.createMr(activeProjectId, { issue_id: selected.id, mr_url: mrUrlInput.trim(), title: selected.title }).then(() => {
                        setMrUrlInput("");
                        void loadIssues();
                      })
                    }
                  >
                    绑定 MR
                  </button>
                </div>
              </div>
            )}
            <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: "0.5rem", display: "grid", gap: "0.45rem" }}>
              <strong style={{ fontSize: "0.84rem" }}>协作评论 ({comments.length})</strong>
              {comments.map((c) => (
                <div key={c.id} style={{ padding: "0.4rem 0.55rem", background: "var(--bg-canvas)", borderRadius: "var(--radius-sm)", fontSize: "0.8rem" }}>
                  <div>{c.body}</div>
                  <div style={{ fontSize: "0.7rem", color: "var(--text-muted)" }}>{c.created_at.slice(0, 19)}</div>
                </div>
              ))}
              <div style={{ display: "flex", gap: "0.4rem" }}>
                <input className="zf-input" value={commentBody} onChange={(e) => setCommentBody(e.target.value)} placeholder="添加评审意见或补充说明..." />
                <button className="zf-btn zf-btn-primary" onClick={handleAddComment}>发送</button>
              </div>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
