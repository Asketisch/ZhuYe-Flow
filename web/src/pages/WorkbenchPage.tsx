import { useEffect, useMemo, useRef, useState } from "react";
import { fetchSseStream } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { ModelPicker } from "../components/ui/ModelPicker";
import { RichMarkdown } from "../components/ui/RichMarkdown";
import { IconCheck, IconClock, IconPlus, IconSettings, IconSparkles, IconStop, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import { WorkspacePane } from "../components/WorkspacePane";
import type { I18nDict } from "../i18n/translations";
import type { AgentRoleRow, RepositoryRecord, WorkflowRecord } from "../types/flow";
import type {
  AssistantGenerationItem,
  AssistantMessageItem,
  AssistantRefItem,
  AssistantSessionItem,
  ExecutorCatalogItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  roles: AgentRoleRow[];
  repositories: RepositoryRecord[];
  onOpenRun: (runId: string) => void;
  onOpenModelSettings?: (executorId: string) => void;
  onImportWorkflowToml?: (toml: string) => void;
}

export function WorkbenchPage({
  dict,
  activeProjectId,
  workflows,
  roles,
  repositories,
  onOpenRun,
  onOpenModelSettings,
  onImportWorkflowToml,
}: Props) {
  const ui = useUiFeedback();
  const [executors, setExecutors] = useState<ExecutorCatalogItem[]>([]);
  const [sessions, setSessions] = useState<AssistantSessionItem[]>([]);
  const [sessionFilter, setSessionFilter] = useState("");
  const [activeId, setActiveId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AssistantMessageItem[]>([]);
  const [generations, setGenerations] = useState<AssistantGenerationItem[]>([]);

  const [executorId, setExecutorId] = useState("zhuye");
  const [model, setModel] = useState("default");
  const [effort, setEffort] = useState("medium");
  const [permMode, setPermMode] = useState<"auto" | "confirm" | "plan">("auto");
  const [repoId, setRepoId] = useState("");
  const [baseBranch, setBaseBranch] = useState("main");
  const [dispatchWfId, setDispatchWfId] = useState("");
  const [input, setInput] = useState("");
  const [refs, setRefs] = useState<AssistantRefItem[]>([]);
  const [steerInput, setSteerInput] = useState("");

  const [sideTab, setSideTab] = useState<"workspace" | "refs" | "hidden">("workspace");
  const [expandedActivity, setExpandedActivity] = useState<Record<string, boolean>>({});
  const [mentionIdx, setMentionIdx] = useState(0);
  const [sending, setSending] = useState(false);
  const [suggestedPrompt, setSuggestedPrompt] = useState<string | null>(null);

  const chatScrollRef = useRef<HTMLDivElement | null>(null);

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeId) ?? null,
    [sessions, activeId],
  );
  const selectedExecutor = useMemo(
    () => executors.find((e) => e.id === executorId) ?? null,
    [executors, executorId],
  );

  // 自动识别当前光标尾部 `@xxx` 片段打开联想菜单
  const activeMentionQuery = useMemo(() => {
    const match = /(?:^|\s)@([^\s@]*)$/.exec(input);
    return match ? match[1].toLowerCase() : null;
  }, [input]);

  const mentionCandidates = useMemo(() => {
    if (activeMentionQuery === null) return [];
    const list: AssistantRefItem[] = [
      ...roles.map((r) => ({ kind: "role", id: r.key, label: r.name, summary: r.description })),
      ...workflows.map((w) => ({ kind: "workflow", id: w.id, label: w.name, summary: w.key })),
      ...repositories.map((rp) => ({ kind: "repo", id: rp.id, label: rp.name, summary: rp.default_branch })),
    ];
    return list
      .filter(
        (c) =>
          !activeMentionQuery ||
          c.label.toLowerCase().includes(activeMentionQuery) ||
          c.id.toLowerCase().includes(activeMentionQuery) ||
          c.kind.includes(activeMentionQuery),
      )
      .slice(0, 8);
  }, [activeMentionQuery, roles, workflows, repositories]);

  async function loadAll() {
    try {
      const [exRes, sessRes] = await Promise.all([
        flowExtApi.listExecutorModels(activeProjectId || undefined),
        flowExtApi.listAssistantSessions(activeProjectId || undefined),
      ]);
      setExecutors(exRes.items);
      setSessions(sessRes.items);
      if (!activeId && sessRes.items.length > 0) {
        setActiveId(sessRes.items[0].id);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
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
      .catch((e) => ui.error(e instanceof Error ? e.message : String(e)));

    const ctrl = new AbortController();
    void fetchSseStream(`/assistant/sessions/${activeId}/stream?follow=true`, {
      signal: ctrl.signal,
      onEvent: (_name, payload) => {
        if (payload && typeof payload === "object" && "id" in payload && "content" in payload) {
          const item = payload as AssistantMessageItem;
          setMessages((prev) => (prev.some((m) => m.id === item.id) ? prev : [...prev, item]));
        }
      },
      onError: (err) => ui.error(err.message),
    });
    return () => ctrl.abort();
  }, [activeId]);

  useEffect(() => {
    if (chatScrollRef.current) {
      chatScrollRef.current.scrollTop = chatScrollRef.current.scrollHeight;
    }
  }, [messages.length]);

  useEffect(() => {
    if (!activeId || messages.length === 0) {
      setSuggestedPrompt(null);
      return;
    }
    const last = messages[messages.length - 1];
    if (last.role !== "assistant") {
      setSuggestedPrompt(null);
      return;
    }
    let cancelled = false;
    void flowExtApi
      .getSuggestedPrompt(activeId)
      .then((res) => {
        if (!cancelled) {
          setSuggestedPrompt(res.enabled && res.suggestion ? res.suggestion : null);
        }
      })
      .catch(() => {
        if (!cancelled) setSuggestedPrompt(null);
      });
    return () => {
      cancelled = true;
    };
  }, [activeId, messages.length]);

  async function handleNewSession() {
    try {
      const s = await flowExtApi.createAssistantSession({
        project_id: activeProjectId,
        repository_id: repoId || null,
        base_branch: baseBranch || null,
        executor_id: executorId,
        model,
        reasoning_effort: effort,
        permission_mode: permMode,
      });
      setSessions((prev) => [s, ...prev]);
      setActiveId(s.id);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteSession(id: string) {
    const ok = await ui.confirm({
      title: "删除对话会话",
      message: "确定永久删除此对话会话及其消息历史？",
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.deleteAssistantSession(id);
      setSessions((prev) => prev.filter((x) => x.id !== id));
      if (activeId === id) setActiveId(null);
      ui.success("会话已删除");
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  function addRef(r: AssistantRefItem) {
    setRefs((prev) => (prev.some((x) => x.kind === r.kind && x.id === r.id) ? prev : [...prev, r]));
  }

  function selectMentionCandidate(c: AssistantRefItem) {
    addRef(c);
    setInput((prev) => prev.replace(/(^|\s)@([^\s@]*)$/, `$1@${c.label} `));
    setMentionIdx(0);
  }

  async function handleSend() {
    if (!input.trim() || sending) return;
    setSending(true);
    try {
      const res = await flowExtApi.sendAssistantChat({
        session_id: activeId,
        project_id: activeProjectId,
        repository_id: repoId || null,
        base_branch: baseBranch || null,
        message: input.trim(),
        executor_id: executorId,
        model,
        reasoning_effort: effort,
        permission_mode: permMode,
        refs,
        extra: dispatchWfId ? { dispatch_workflow_id: dispatchWfId } : {},
      });
      if (!activeId) setActiveId(res.session_id);
      setInput("");
      setMessages((prev) => {
        const next = [...prev];
        if (!next.some((m) => m.id === res.user_message.id)) next.push(res.user_message);
        if (!next.some((m) => m.id === res.assistant_message.id)) next.push(res.assistant_message);
        return next;
      });
      setGenerations((prev) => [...prev, res.generation]);
      if (res.dispatched_run?.id) {
        ui.success(`已创建工作流 Run ${res.dispatched_run.id.slice(0, 8)}`);
      }
      await loadAll();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSending(false);
    }
  }

  const waitingGen = generations.find((g) => g.status === "waiting_confirm");
  const runningGen = generations.find((g) => g.status === "running");

  const filteredSessions = useMemo(() => {
    const q = sessionFilter.trim().toLowerCase();
    return q ? sessions.filter((s) => s.title.toLowerCase().includes(q)) : sessions;
  }, [sessions, sessionFilter]);

  const draftAssets = useMemo(() => {
    const out: Array<{ key: string; name: string; description?: string; toml: string }> = [];
    for (const m of messages) {
      if (Array.isArray(m.assets_json)) {
        for (const a of m.assets_json as Array<Record<string, unknown>>) {
          if (a.kind === "workflow_draft" && typeof a.toml === "string") {
            out.push({
              key: String(a.key || "draft"),
              name: String(a.name || "Workflow Draft"),
              description: typeof a.description === "string" ? a.description : undefined,
              toml: a.toml,
            });
          }
        }
      }
    }
    return out;
  }, [messages]);

  const effortOptions = selectedExecutor?.effort_levels?.length
    ? selectedExecutor.effort_levels
    : ["low", "medium", "high"];

  const cols = sideTab !== "hidden" ? "245px 1fr 410px" : "245px 1fr";

  return (
    <div style={{ display: "grid", gridTemplateColumns: cols, gap: "0.75rem", height: "calc(100vh - 96px)", minHeight: 540 }}>
      {/* 左：对话会话列表 */}
      <aside className="zf-card" style={{ display: "flex", flexDirection: "column", gap: "0.5rem", overflow: "hidden" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong style={{ fontSize: "0.9rem" }}>AI 对话会话</strong>
          <button className="zf-btn zf-btn-primary" style={{ padding: "0.25rem 0.6rem" }} onClick={() => void handleNewSession()}>
            <IconPlus size={13} /> 新建
          </button>
        </div>
        <input
          className="zf-input"
          style={{ fontSize: "0.76rem", padding: "0.3rem 0.5rem" }}
          placeholder="检索会话..."
          value={sessionFilter}
          onChange={(e) => setSessionFilter(e.target.value)}
        />
        <div style={{ flex: 1, overflowY: "auto", display: "grid", gap: "0.35rem", alignContent: "start" }}>
          {filteredSessions.map((s) => (
            <div
              key={s.id}
              onClick={() => setActiveId(s.id)}
              style={{
                padding: "0.5rem 0.6rem",
                borderRadius: 8,
                cursor: "pointer",
                border: activeId === s.id ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
                background: activeId === s.id ? "var(--bg-subtle)" : "transparent",
              }}
            >
              <div style={{ fontWeight: 500, fontSize: "0.84rem", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                {s.title}
              </div>
              <div style={{ fontSize: "0.71rem", color: "var(--text-muted)", display: "flex", justifyContent: "space-between", marginTop: 3 }}>
                <span>{s.executor_id} · {s.permission_mode}</span>
                <button
                  style={{ background: "none", border: "none", color: "var(--status-danger)", cursor: "pointer", padding: 0 }}
                  onClick={(e) => {
                    e.stopPropagation();
                    void handleDeleteSession(s.id);
                  }}
                >
                  <IconTrash size={12} />
                </button>
              </div>
            </div>
          ))}
        </div>
      </aside>

      {/* 中：实时对话流与 @ 引用编辑框 */}
      <section className="zf-card" style={{ display: "flex", flexDirection: "column", gap: "0.6rem", overflow: "hidden", minWidth: 0 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap", borderBottom: "1px solid var(--border-subtle)", paddingBottom: "0.45rem" }}>
          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
            <select
              className="zf-select"
              style={{ width: 135 }}
              value={executorId}
              onChange={(e) => {
                const nextId = e.target.value;
                setExecutorId(nextId);
                const ex = executors.find((x) => x.id === nextId);
                if (ex?.default_model) {
                  setModel(ex.default_model);
                } else if (ex?.models[0]) {
                  setModel(ex.models[0].id);
                }
              }}
            >
              {executors.map((ex) => (
                <option key={ex.id} value={ex.id}>
                  {ex.display_name}
                </option>
              ))}
            </select>
            <ModelPicker
              value={model}
              width={165}
              searchPlaceholder={dict.modelPickerSearch}
              showAllLabel={dict.modelPickerShowAll}
              collapseLabel={dict.modelPickerCollapse}
              noMatchLabel={dict.modelPickerNoMatch}
              customUseLabel={dict.modelPickerUseCustom}
              settingsLabel={dict.modelPickerConfigure}
              onOpenSettings={
                onOpenModelSettings ? () => onOpenModelSettings(executorId) : undefined
              }
              options={(() => {
                const seen = new Set<string>();
                const out: Array<{ id: string; label: string; group: string; description?: string }> = [];
                for (const ex of executors) {
                  for (const m of ex.models) {
                    const key = `${ex.id}:${m.id}`;
                    if (seen.has(key)) continue;
                    seen.add(key);
                    out.push({
                      id: m.id,
                      label: m.label,
                      group: ex.display_name,
                      description: m.id !== m.label ? m.id : undefined,
                    });
                  }
                }
                if (out.length === 0) {
                  out.push({
                    id: "default",
                    label: "default",
                    group: selectedExecutor?.display_name || "Default",
                  });
                }
                return out;
              })()}
              onChange={(mid) => {
                setModel(mid);
                const owner = executors.find((ex) => ex.models.some((m) => m.id === mid));
                if (owner && owner.id !== executorId) {
                  setExecutorId(owner.id);
                }
              }}
            />
            <select className="zf-select" style={{ width: 92 }} value={effort} onChange={(e) => setEffort(e.target.value)}>
              {effortOptions.map((ef) => (
                <option key={ef} value={ef}>
                  {ef}
                </option>
              ))}
            </select>
            <select className="zf-select" style={{ width: 100 }} value={permMode} onChange={(e) => setPermMode(e.target.value as typeof permMode)}>
              <option value="auto">auto</option>
              <option value="confirm">confirm</option>
              <option value="plan">plan</option>
            </select>
            {onOpenModelSettings && (
              <button
                type="button"
                className="zf-btn"
                style={{ fontSize: "0.75rem", padding: "0.3rem 0.5rem" }}
                title={dict.modelPickerConfigure}
                onClick={() => onOpenModelSettings(executorId)}
              >
                <IconSettings size={13} />
                <span>{dict.modelCfgQuickBtn}</span>
              </button>
            )}
          </div>
          <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
            <button
              className={`zf-btn ${sideTab === "workspace" ? "zf-btn-primary" : ""}`}
              style={{ fontSize: "0.75rem", padding: "0.28rem 0.55rem" }}
              onClick={() => setSideTab((s) => (s === "workspace" ? "hidden" : "workspace"))}
            >
              工作区
            </button>
            <button
              className={`zf-btn ${sideTab === "refs" ? "zf-btn-primary" : ""}`}
              style={{ fontSize: "0.75rem", padding: "0.28rem 0.55rem" }}
              onClick={() => setSideTab((s) => (s === "refs" ? "hidden" : "refs"))}
            >
              草案 ({draftAssets.length})
            </button>
          </div>
        </div>

        {/* 消息流 */}
        <div ref={chatScrollRef} style={{ flex: 1, overflowY: "auto", display: "grid", gap: "0.65rem", alignContent: "start", paddingRight: 4 }}>
          {messages.length === 0 && (
            <div style={{ display: "grid", gap: "0.75rem", padding: "1.2rem 0.5rem" }}>
              <div style={{ color: "var(--text-muted)", fontSize: "0.88rem" }}>
                输入 `@` 可精准关联团队角色、工作流或代码库；也可以直接使用下方快速场景开始：
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(200px, 1fr))", gap: "0.55rem" }}>
                {[
                  {
                    title: "生成一条代码交付工作流",
                    desc: "自动合成包含规划、自纠错实现与审批节点的标准 TOML",
                    prompt: "请设计并生成一条包含需求分析、自动测试验证和人工审批的工作流",
                  },
                  {
                    title: "梳理项目上下文与需求状态",
                    desc: "检查当前项目的工作流、可用角色与待处理需求",
                    prompt: "帮我检查当前项目资产、角色配置与需求优先级概况",
                  },
                  {
                    title: "Confirm 安全确认提案模式",
                    desc: "先生成执行提案与风险提示，确认后再执行",
                    prompt: "检查仓库近期变更并准备触发交付流程",
                  },
                ].map((card) => (
                  <button
                    key={card.title}
                    className="zf-card"
                    style={{ textAlign: "left", cursor: "pointer", padding: "0.75rem" }}
                    onClick={() => setInput(card.prompt)}
                  >
                    <div style={{ fontWeight: 600, fontSize: "0.84rem", display: "flex", alignItems: "center", gap: 6 }}>
                      <IconSparkles size={14} /> {card.title}
                    </div>
                    <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", marginTop: 4 }}>{card.desc}</div>
                  </button>
                ))}
              </div>
            </div>
          )}

          {messages.map((m) => {
            const activities = Array.isArray(m.activity_json) ? m.activity_json : [];
            const isActOpen = Boolean(expandedActivity[m.id]);
            const assets = Array.isArray(m.assets_json)
              ? (m.assets_json as Array<Record<string, unknown>>)
              : [];
            return (
              <div
                key={m.id}
                style={{
                  padding: "0.7rem 0.85rem",
                  borderRadius: 10,
                  background: m.role === "user" ? "var(--bg-subtle)" : "transparent",
                  border: "1px solid var(--border-subtle)",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.74rem", color: "var(--text-muted)", marginBottom: 6 }}>
                  <strong>{m.role === "user" ? "You" : `Assistant (${m.executor_id} / ${m.model})`}</strong>
                  <span>{new Date(m.created_at).toLocaleTimeString()}</span>
                </div>

                {activities.length > 0 && (
                  <div style={{ marginBottom: 8 }}>
                    <button
                      className="zf-btn"
                      style={{ padding: "0.18rem 0.5rem", fontSize: "0.73rem" }}
                      onClick={() => setExpandedActivity((p) => ({ ...p, [m.id]: !isActOpen }))}
                    >
                      <IconClock size={12} /> 执行轨迹 ({activities.length} 步) {isActOpen ? "▾" : "▸"}
                    </button>
                    {isActOpen && (
                      <div style={{ marginTop: 6, padding: "0.45rem 0.65rem", borderRadius: 6, background: "var(--bg-subtle)", display: "grid", gap: 4 }}>
                        {activities.map((a, idx) => (
                          <div key={idx} style={{ fontSize: "0.76rem", display: "flex", gap: 6, alignItems: "center" }}>
                            <IconCheck size={12} />
                            <strong>{a.title}</strong>
                            {a.detail && <span style={{ color: "var(--text-muted)" }}>— {a.detail}</span>}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                <RichMarkdown
                  text={m.content}
                  onImportWorkflowToml={onImportWorkflowToml}
                  importLabel="导入到 Studio"
                />

                {assets.map((asset, idx) =>
                  asset.kind === "workflow_draft" && typeof asset.toml === "string" ? (
                    <div
                      key={idx}
                      style={{
                        marginTop: 8,
                        padding: "0.55rem 0.75rem",
                        borderRadius: 8,
                        border: "1px solid var(--accent-amber)",
                        background: "var(--accent-amber-soft)",
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        gap: 8,
                        flexWrap: "wrap",
                      }}
                    >
                      <div style={{ fontSize: "0.8rem" }}>
                        <strong>工作流草案已就绪:</strong> <code>{String(asset.key || "draft")}</code> · {String(asset.name || "")}
                      </div>
                      {onImportWorkflowToml && (
                        <button
                          className="zf-btn zf-btn-primary"
                          style={{ fontSize: "0.75rem", padding: "0.25rem 0.65rem" }}
                          onClick={() => onImportWorkflowToml(String(asset.toml))}
                        >
                          在 Studio 画布打开
                        </button>
                      )}
                    </div>
                  ) : null,
                )}
              </div>
            );
          })}

          {runningGen && (
            <div
              className="zf-card"
              style={{
                borderColor: "var(--status-running)",
                background: "var(--bg-subtle)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
                flexWrap: "wrap",
              }}
            >
              <span style={{ fontSize: "0.8rem" }}>生成任务进行中 ({runningGen.id.slice(0, 8)})...</span>
              <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                <input
                  className="zf-input"
                  style={{ width: 190, fontSize: "0.76rem" }}
                  placeholder="发送纠偏 steer 指令..."
                  value={steerInput}
                  onChange={(e) => setSteerInput(e.target.value)}
                />
                <button
                  className="zf-btn"
                  style={{ fontSize: "0.75rem" }}
                  onClick={() => {
                    if (!steerInput.trim()) return;
                    void flowExtApi
                      .steerAssistantGen(runningGen.id, steerInput.trim())
                      .then(() => {
                        setSteerInput("");
                        ui.info("已下发 Steer 纠偏指令");
                      })
                      .catch((e) => ui.error(String(e)));
                  }}
                >
                  Steer
                </button>
                <button
                  className="zf-btn zf-btn-danger"
                  style={{ fontSize: "0.75rem" }}
                  onClick={() =>
                    void flowExtApi
                      .cancelAssistantGen(runningGen.id)
                      .then(() => loadAll())
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  <IconStop size={12} /> 取消生成
                </button>
              </div>
            </div>
          )}

          {waitingGen && (
            <div className="zf-card" style={{ borderColor: "var(--accent-amber)", display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
              <span style={{ fontSize: "0.83rem" }}>当前处于 confirm 权限模式：请确认是否继续执行此提案。</span>
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  className="zf-btn zf-btn-primary"
                  onClick={() =>
                    void flowExtApi
                      .confirmAssistantGen(waitingGen.id, "approved")
                      .then(() => {
                        if (activeId) {
                          return flowExtApi.listAssistantMessages(activeId).then((r) => setGenerations(r.generations));
                        }
                      })
                      .then(() => ui.success("已批准执行"))
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  确认执行
                </button>
                <button
                  className="zf-btn zf-btn-danger"
                  onClick={() =>
                    void flowExtApi
                      .confirmAssistantGen(waitingGen.id, "rejected")
                      .then(() => {
                        if (activeId) {
                          return flowExtApi.listAssistantMessages(activeId).then((r) => setGenerations(r.generations));
                        }
                      })
                      .then(() => ui.info("已拒绝执行"))
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  拒绝
                </button>
              </div>
            </div>
          )}
        </div>

        {/* 底部 @引用 / 仓库 / 工作流快捷绑定栏 + `@` 弹出菜单 */}
        <div style={{ position: "relative", borderTop: "1px solid var(--border-subtle)", paddingTop: "0.5rem", display: "grid", gap: "0.45rem" }}>
          {mentionCandidates.length > 0 && (
            <div
              className="zf-card"
              style={{
                position: "absolute",
                bottom: "100%",
                left: 0,
                width: "min(440px, 100%)",
                marginBottom: 6,
                padding: "0.35rem",
                zIndex: 50,
                display: "grid",
                gap: 3,
              }}
            >
              <div style={{ fontSize: "0.7rem", color: "var(--text-muted)", padding: "2px 6px" }}>
                @ 上下文补全（↑↓ 选择，Enter/点击插入）
              </div>
              {mentionCandidates.map((c, idx) => (
                <button
                  key={`${c.kind}-${c.id}`}
                  onClick={() => selectMentionCandidate(c)}
                  style={{
                    textAlign: "left",
                    padding: "0.35rem 0.55rem",
                    borderRadius: 6,
                    border: "none",
                    cursor: "pointer",
                    display: "flex",
                    justifyContent: "space-between",
                    background: idx === mentionIdx ? "var(--bg-subtle)" : "transparent",
                    color: "var(--text-primary)",
                    fontSize: "0.8rem",
                  }}
                >
                  <span>
                    <strong style={{ color: "var(--accent-amber)" }}>@{c.kind}</strong> {c.label}
                  </span>
                  <span style={{ color: "var(--text-muted)", fontSize: "0.74rem" }}>{c.summary}</span>
                </button>
              ))}
            </div>
          )}

          <div style={{ display: "flex", gap: 4, flexWrap: "wrap", alignItems: "center" }}>
            <select className="zf-select" style={{ width: 155, fontSize: "0.76rem" }} value={repoId} onChange={(e) => setRepoId(e.target.value)}>
              <option value="">绑定仓库 (可选)</option>
              {repositories.map((rp) => (
                <option key={rp.id} value={rp.id}>
                  {rp.name}
                </option>
              ))}
            </select>
            {repoId && (
              <input
                className="zf-input"
                style={{ width: 100, fontSize: "0.76rem" }}
                placeholder="branch"
                value={baseBranch}
                onChange={(e) => setBaseBranch(e.target.value)}
              />
            )}
            <select className="zf-select" style={{ width: 165, fontSize: "0.76rem" }} value={dispatchWfId} onChange={(e) => setDispatchWfId(e.target.value)}>
              <option value="">仅对话不派发 Run</option>
              {workflows.map((w) => (
                <option key={w.id} value={w.id}>
                  派发: {w.name}
                </option>
              ))}
            </select>
            {refs.map((r) => (
              <span key={`${r.kind}-${r.id}`} className="zf-badge" style={{ cursor: "pointer" }} onClick={() => setRefs((prev) => prev.filter((x) => x.id !== r.id))}>
                @{r.kind}:{r.label} ×
              </span>
            ))}
          </div>

          {suggestedPrompt && !input.trim() && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                flexWrap: "wrap",
                padding: "0.3rem 0.55rem",
                borderRadius: 6,
                background: "var(--bg-subtle)",
                border: "1px solid var(--border-subtle)",
                fontSize: "0.78rem",
              }}
            >
              <span className="zf-badge">{dict.suggestedPromptLabel}</span>
              <span style={{ color: "var(--text-primary)", flex: 1, minWidth: 160 }}>{suggestedPrompt}</span>
              <button
                className="zf-btn zf-btn-primary"
                style={{ fontSize: "0.72rem", padding: "0.18rem 0.55rem" }}
                onClick={() => {
                  setInput(suggestedPrompt);
                  setSuggestedPrompt(null);
                }}
              >
                {dict.suggestedPromptApply}
              </button>
              <button
                className="zf-btn"
                style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }}
                onClick={() => setSuggestedPrompt(null)}
              >
                {dict.suggestedPromptDismiss}
              </button>
            </div>
          )}

          <div style={{ display: "flex", gap: "0.5rem" }}>
            <textarea
              className="zf-textarea"
              rows={2}
              placeholder="输入工程指令（输入 @ 选择角色/工作流/仓库，⌘/Ctrl+Enter 发送）..."
              value={input}
              onChange={(e) => {
                setInput(e.target.value);
                setMentionIdx(0);
              }}
              onKeyDown={(e) => {
                if (mentionCandidates.length > 0) {
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    setMentionIdx((i) => Math.min(mentionCandidates.length - 1, i + 1));
                    return;
                  }
                  if (e.key === "ArrowUp") {
                    e.preventDefault();
                    setMentionIdx((i) => Math.max(0, i - 1));
                    return;
                  }
                  if (e.key === "Enter" && !e.shiftKey && !e.metaKey && !e.ctrlKey) {
                    e.preventDefault();
                    selectMentionCandidate(mentionCandidates[mentionIdx]);
                    return;
                  }
                }
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                  e.preventDefault();
                  void handleSend();
                }
              }}
            />
            <button className="zf-btn zf-btn-primary" disabled={sending} onClick={() => void handleSend()}>
              {sending ? "执行中" : "发送"}
            </button>
          </div>
        </div>
      </section>

      {/* 右：工作区文件 / Diff / 生成草案侧栏 */}
      {sideTab !== "hidden" && (
        <aside className="zf-card" style={{ overflowY: "auto", display: "grid", gap: "0.6rem", alignContent: "start" }}>
          {sideTab === "workspace" && (
            <>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong>对话工作区</strong>
                {activeSession?.workspace_run_id && (
                  <button className="zf-btn" style={{ fontSize: "0.75rem" }} onClick={() => onOpenRun(activeSession.workspace_run_id!)}>
                    Run 详情 →
                  </button>
                )}
              </div>
              {activeSession?.workspace_run_id ? (
                <WorkspacePane kind="run" targetId={activeSession.workspace_run_id} />
              ) : (
                <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", lineHeight: 1.55 }}>
                  在发送栏中选择一个「派发工作流」发送消息后，此处将自动挂载隔离沙盒工作区，支持直接编辑文件、查看 Diff 与执行终端命令。
                </div>
              )}
            </>
          )}

          {sideTab === "refs" && (
            <div style={{ display: "grid", gap: "0.6rem" }}>
              <strong>工作流草案 & 快捷引用 ({draftAssets.length})</strong>
              {draftAssets.length === 0 && (
                <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>
                  发送「生成一条包含…的工作流」后，AI 输出的结构化草案会汇总在这里，支持一键导入 Studio。
                </div>
              )}
              {draftAssets.map((d) => (
                <div key={d.key} className="zf-card" style={{ padding: "0.6rem", background: "var(--bg-subtle)", display: "grid", gap: 6 }}>
                  <div style={{ fontWeight: 600, fontSize: "0.84rem" }}>{d.name}</div>
                  <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>key: {d.key}</div>
                  {onImportWorkflowToml && (
                    <button className="zf-btn zf-btn-primary" style={{ fontSize: "0.75rem" }} onClick={() => onImportWorkflowToml(d.toml)}>
                      导入到 Studio 画布
                    </button>
                  )}
                </div>
              ))}
              <strong style={{ fontSize: "0.82rem", marginTop: 6 }}>快捷添加 @引用</strong>
              <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                {roles.slice(0, 6).map((r) => (
                  <button
                    key={r.id}
                    className="zf-btn"
                    style={{ fontSize: "0.72rem", padding: "0.18rem 0.5rem" }}
                    onClick={() => addRef({ kind: "role", id: r.key, label: r.name })}
                  >
                    @{r.name}
                  </button>
                ))}
                {workflows.slice(0, 4).map((w) => (
                  <button
                    key={w.id}
                    className="zf-btn"
                    style={{ fontSize: "0.72rem", padding: "0.18rem 0.5rem" }}
                    onClick={() => addRef({ kind: "workflow", id: w.id, label: w.name })}
                  >
                    @{w.name}
                  </button>
                ))}
              </div>
            </div>
          )}
        </aside>
      )}
    </div>
  );
}
