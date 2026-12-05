import { useEffect, useMemo, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import { WorkspacePane } from "../components/WorkspacePane";
import type {
  AgentRoleRow,
  RepositoryRecord,
  WorkflowRecord,
} from "../types/flow";
import type {
  AssistantGenerationItem,
  AssistantMessageItem,
  AssistantRefItem,
  AssistantSessionItem,
  ExecutorCatalogItem,
} from "../types/flowExt";

interface Props {
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  roles: AgentRoleRow[];
  repositories: RepositoryRecord[];
  onOpenRun: (runId: string) => void;
}

export function WorkbenchPage({
  activeProjectId,
  workflows,
  roles,
  repositories,
  onOpenRun,
}: Props) {
  const [executors, setExecutors] = useState<ExecutorCatalogItem[]>([]);
  const [sessions, setSessions] = useState<AssistantSessionItem[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AssistantMessageItem[]>([]);
  const [generations, setGenerations] = useState<AssistantGenerationItem[]>([]);

  const [executorId, setExecutorId] = useState("zhuye");
  const [model, setModel] = useState("default");
  const [effort, setEffort] = useState("medium");
  const [permMode, setPermMode] = useState<"auto" | "confirm" | "plan">("auto");
  const [dispatchWfId, setDispatchWfId] = useState("");
  const [input, setInput] = useState("");
  const [refs, setRefs] = useState<AssistantRefItem[]>([]);
  const [showWorkspace, setShowWorkspace] = useState(true);
  const [sending, setSending] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeId) ?? null,
    [sessions, activeId],
  );
  const selectedExecutor = useMemo(
    () => executors.find((e) => e.id === executorId) ?? null,
    [executors, executorId],
  );

  async function loadAll() {
    try {
      const [exRes, sessRes] = await Promise.all([
        flowExtApi.listExecutorModels(),
        flowExtApi.listAssistantSessions(activeProjectId || undefined),
      ]);
      setExecutors(exRes.items);
      setSessions(sessRes.items);
      if (!activeId && sessRes.items.length > 0) {
        setActiveId(sessRes.items[0].id);
      }
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  useEffect(() => {
    if (!activeId) {
      setMessages([]);
      setGenerations([]);
      return;
    }
    void flowExtApi
      .listAssistantMessages(activeId)
      .then((res) => {
        setMessages(res.items);
        setGenerations(res.generations);
      })
      .catch(() => {});
  }, [activeId]);

  async function handleNewSession() {
    try {
      const s = await flowExtApi.createAssistantSession({
        project_id: activeProjectId,
        title: "新工程对话",
        executor_id: executorId,
        model,
        permission_mode: permMode,
      });
      setSessions((prev) => [s, ...prev]);
      setActiveId(s.id);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleSend() {
    if (!input.trim() || sending) return;
    setSending(true);
    setMsg(null);
    try {
      const res = await flowExtApi.sendAssistantChat({
        session_id: activeId,
        project_id: activeProjectId,
        message: input.trim(),
        executor_id: executorId,
        model,
        reasoning_effort: effort,
        permission_mode: permMode,
        refs,
        extra: dispatchWfId ? { dispatch_workflow_id: dispatchWfId } : {},
      });
      setInput("");
      setRefs([]);
      if (!activeId) setActiveId(res.session_id);
      await loadAll();
      const refreshed = await flowExtApi.listAssistantMessages(res.session_id);
      setMessages(refreshed.items);
      setGenerations(refreshed.generations);
      if (res.dispatched_run?.id) {
        setShowWorkspace(true);
      }
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    } finally {
      setSending(false);
    }
  }

  function addQuickRef(kind: string, id: string, label: string) {
    setRefs((prev) => (prev.some((p) => p.kind === kind && p.id === id) ? prev : [...prev, { kind, id, label }]));
  }

  return (
    <div style={{ display: "grid", gridTemplateColumns: showWorkspace && activeSession?.workspace_run_id ? "240px 1fr 440px" : "240px 1fr", gap: "0.9rem", minHeight: "76vh" }}>
      {/* 左侧会话列表 */}
      <aside className="zf-card" style={{ padding: "0.75rem", display: "grid", gridTemplateRows: "auto 1fr", gap: "0.65rem" }}>
        <button className="zf-btn zf-btn-primary" onClick={() => void handleNewSession()}>
          + 新建 AI 对话
        </button>
        <div style={{ display: "grid", gap: "0.35rem", alignContent: "start", overflowY: "auto" }}>
          {sessions.map((s) => (
            <div
              key={s.id}
              onClick={() => setActiveId(s.id)}
              style={{
                padding: "0.55rem 0.65rem",
                borderRadius: 8,
                cursor: "pointer",
                border: "1px solid var(--border-subtle)",
                background: s.id === activeId ? "var(--bg-subtle)" : "transparent",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: "0.4rem",
              }}
            >
              <div style={{ minWidth: 0 }}>
                <div style={{ fontSize: "0.86rem", fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                  {s.title}
                </div>
                <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                  {s.executor_id} · {s.usage.input_tokens + s.usage.output_tokens} tok
                </div>
              </div>
              <button
                className="zf-btn"
                style={{ padding: "0.1rem 0.4rem", fontSize: "0.72rem" }}
                onClick={(e) => {
                  e.stopPropagation();
                  void flowExtApi.deleteAssistantSession(s.id).then(() => {
                    if (activeId === s.id) setActiveId(null);
                    void loadAll();
                  });
                }}
              >
                ×
              </button>
            </div>
          ))}
        </div>
      </aside>

      {/* 中间对话区 */}
      <section className="zf-card" style={{ padding: "0.85rem", display: "grid", gridTemplateRows: "auto 1fr auto", gap: "0.75rem" }}>
        <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center", borderBottom: "1px solid var(--border-subtle)", paddingBottom: "0.6rem" }}>
          <strong style={{ marginRight: "auto" }}>{activeSession?.title || "AI 主机器人工作台"}</strong>
          <select className="zf-select" style={{ width: 150 }} value={executorId} onChange={(e) => {
            setExecutorId(e.target.value);
            const found = executors.find((x) => x.id === e.target.value);
            if (found?.models[0]) setModel(found.models[0].id);
          }}>
            {executors.map((ex) => (
              <option key={ex.id} value={ex.id}>{ex.display_name}</option>
            ))}
          </select>
          <select className="zf-select" style={{ width: 150 }} value={model} onChange={(e) => setModel(e.target.value)}>
            {(selectedExecutor?.models || [{ id: "default", label: "default" }]).map((m) => (
              <option key={m.id} value={m.id}>{m.label}</option>
            ))}
          </select>
          <select className="zf-select" style={{ width: 95 }} value={effort} onChange={(e) => setEffort(e.target.value)}>
            <option value="low">低思考</option>
            <option value="medium">中思考</option>
            <option value="high">高思考</option>
          </select>
          <select className="zf-select" style={{ width: 115 }} value={permMode} onChange={(e) => setPermMode(e.target.value as "auto" | "confirm" | "plan")}>
            <option value="auto">Auto 自动</option>
            <option value="confirm">Confirm 确认</option>
            <option value="plan">Plan 只读</option>
          </select>
          {activeSession?.workspace_run_id && (
            <button className="zf-btn" onClick={() => setShowWorkspace((v) => !v)}>
              {showWorkspace ? "收起工作区" : "打开工作区"}
            </button>
          )}
        </div>

        <div style={{ overflowY: "auto", display: "grid", gap: "0.65rem", alignContent: "start", maxHeight: "54vh", paddingRight: "0.25rem" }}>
          {messages.length === 0 && (
            <div style={{ color: "var(--text-muted)", fontSize: "0.88rem", padding: "1.5rem", textAlign: "center" }}>
              直接输入研发需求、使用 `@` 引用角色/工作流/仓库，或在下方选择关联工作流以在对话工作区内一键执行。
            </div>
          )}
          {messages.map((m) => (
            <div
              key={m.id}
              style={{
                padding: "0.7rem 0.85rem",
                borderRadius: 10,
                background: m.role === "user" ? "var(--bg-subtle)" : "var(--bg-surface)",
                border: "1px solid var(--border-subtle)",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.75rem", color: "var(--text-muted)", marginBottom: "0.35rem" }}>
                <span>{m.role === "user" ? "你" : `AI 助手 (${m.executor_id}/${m.model})`}</span>
                <span>{m.token_usage_json?.output_tokens ? `+${m.token_usage_json.output_tokens} tok` : ""}</span>
              </div>
              {m.activity_json && m.activity_json.length > 0 && (
                <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", marginBottom: "0.45rem" }}>
                  {m.activity_json.map((a, idx) => (
                    <span key={idx} className="zf-badge">{a.title}: {a.detail}</span>
                  ))}
                </div>
              )}
              <div style={{ whiteSpace: "pre-wrap", fontSize: "0.88rem", lineHeight: 1.55 }}>
                {m.content.split("\n").map((line, li) => (
                  <div key={li}>
                    {line.split(/(\*\*[^*]+\*\*|`[^`]+`)/g).map((seg, si) => {
                      if (seg.startsWith("**") && seg.endsWith("**")) {
                        return <strong key={si}>{seg.slice(2, -2)}</strong>;
                      }
                      if (seg.startsWith("`") && seg.endsWith("`")) {
                        return (
                          <code key={si} style={{ background: "var(--bg-subtle)", padding: "0.08rem 0.3rem", borderRadius: 4, fontSize: "0.82rem" }}>
                            {seg.slice(1, -1)}
                          </code>
                        );
                      }
                      return <span key={si}>{seg}</span>;
                    })}
                  </div>
                ))}
              </div>
            </div>
          ))}

          {generations
            .filter((g) => g.status === "waiting_confirm")
            .map((g) => (
              <div key={g.id} className="zf-card" style={{ borderColor: "var(--accent-amber)", padding: "0.75rem", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.85rem" }}>
                  高危写操作/派发待你确认：{g.approval_payload?.message || "确认继续执行"}
                </span>
                <div style={{ display: "flex", gap: "0.4rem" }}>
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      void flowExtApi.confirmAssistantGen(g.id, "approved").then(() => {
                        if (activeId) {
                          void flowExtApi.listAssistantMessages(activeId).then((r) => setGenerations(r.generations));
                        }
                      })
                    }
                  >
                    批准执行
                  </button>
                  <button
                    className="zf-btn"
                    onClick={() =>
                      void flowExtApi.confirmAssistantGen(g.id, "rejected").then(() => {
                        if (activeId) {
                          void flowExtApi.listAssistantMessages(activeId).then((r) => setGenerations(r.generations));
                        }
                      })
                    }
                  >
                    拒绝
                  </button>
                </div>
              </div>
            ))}
        </div>

        {/* 底部 @引用 + 派发联动 + 输入框 */}
        <div style={{ display: "grid", gap: "0.45rem", borderTop: "1px solid var(--border-subtle)", paddingTop: "0.6rem" }}>
          <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap", alignItems: "center" }}>
            <span style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>快捷 @引用:</span>
            {roles.slice(0, 3).map((r) => (
              <button key={r.id} className="zf-btn" style={{ padding: "0.15rem 0.45rem", fontSize: "0.75rem" }} onClick={() => addQuickRef("role", r.key, r.name)}>
                @role:{r.key}
              </button>
            ))}
            {workflows.slice(0, 2).map((w) => (
              <button key={w.id} className="zf-btn" style={{ padding: "0.15rem 0.45rem", fontSize: "0.75rem" }} onClick={() => addQuickRef("workflow", w.id, w.name)}>
                @workflow:{w.key}
              </button>
            ))}
            {repositories.slice(0, 2).map((repo) => (
              <button key={repo.id} className="zf-btn" style={{ padding: "0.15rem 0.45rem", fontSize: "0.75rem" }} onClick={() => addQuickRef("repository", repo.id, repo.name)}>
                @repo:{repo.name}
              </button>
            ))}
            <select className="zf-select" style={{ width: 190, marginLeft: "auto" }} value={dispatchWfId} onChange={(e) => setDispatchWfId(e.target.value)}>
              <option value="">（可选）随对话派发工作流...</option>
              {workflows.map((w) => (
                <option key={w.id} value={w.id}>{w.name}</option>
              ))}
            </select>
          </div>
          {refs.length > 0 && (
            <div style={{ display: "flex", gap: "0.3rem", flexWrap: "wrap" }}>
              {refs.map((r, i) => (
                <span key={i} className="zf-badge" style={{ cursor: "pointer" }} onClick={() => setRefs((prev) => prev.filter((_, idx) => idx !== i))}>
                  @{r.kind}:{r.label} ×
                </span>
              ))}
            </div>
          )}
          <div style={{ display: "flex", gap: "0.5rem" }}>
            <textarea
              className="zf-input"
              rows={2}
              placeholder="向 AI 助手描述你的需求，或输入「分析当前项目待交付工作流」..."
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void handleSend();
              }}
            />
            <button className="zf-btn zf-btn-primary" disabled={sending} onClick={() => void handleSend()}>
              {sending ? "生成中..." : "发送 (⌘↵)"}
            </button>
          </div>
          {msg && <div style={{ fontSize: "0.78rem", color: "var(--accent-amber)" }}>{msg}</div>}
        </div>
      </section>

      {/* 右侧对话工作区联动面板 */}
      {showWorkspace && activeSession?.workspace_run_id && (
        <aside className="zf-card" style={{ padding: "0.75rem", display: "grid", gridTemplateRows: "auto 1fr", gap: "0.5rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong style={{ fontSize: "0.88rem" }}>对话工作区 ({activeSession.workspace_run_id.slice(0, 8)})</strong>
            <button className="zf-btn" onClick={() => onOpenRun(activeSession.workspace_run_id!)}>打开完整 Run</button>
          </div>
          <WorkspacePane kind="run" targetId={activeSession.workspace_run_id} />
        </aside>
      )}
    </div>
  );
}
