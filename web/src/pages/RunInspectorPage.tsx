import { useEffect, useMemo, useRef, useState } from "react";
import { apiFetchBlob, apiFetchText, fetchSseStream, flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { FlowCanvas } from "../components/FlowCanvas";
import { JumpBackModal } from "../components/JumpBackModal";
import { NodeInteractionPanel } from "../components/NodeInteractionPanel";
import { RunCheckpointForkPanel } from "../components/run/RunCheckpointForkPanel";
import { RunMacroProgressView } from "../components/run/RunMacroProgressView";
import { RunManagerPanel } from "../components/RunManagerPanel";
import { ToolForgeModal } from "../components/ToolForgeModal";
import { DiffViewer } from "../components/ui/DiffViewer";
import { RichMarkdown } from "../components/ui/RichMarkdown";
import { useUiFeedback } from "../components/ui/ToastProvider";
import { WorkspacePane } from "../components/WorkspacePane";
import { toggleRuntimeBreakpoint } from "../studio/dagControls";
import { useReviewComments } from "../utils/reviewComments";
import type { I18nDict } from "../i18n/translations";
import type {
  ApprovalRecord,
  ArtifactRecord,
  NodeRunRecord,
  PauseMode,
  RunEventRecord,
  RunRecord,
  SandboxRecord,
} from "../types/flow";
import type {
  CapabilityRequestItem,
  RunEvaluationItem,
  RunManagerOverview,
  RunPreviewItem,
  RunProgressOverview,
  SubflowInvocationItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  runs: RunRecord[];
  selectedRunId: string | null;
  onSelectRun: (runId: string) => void;
  onOpenSandbox?: (sandboxId: string) => void;
  onNavigateTab?: (tab: string) => void;
  onRefresh: () => void;
}

const TERMINAL_STATUSES = new Set(["succeeded", "failed", "cancelled"]);

function formatDurationMs(start?: string | null, end?: string | null): string {
  if (!start) return "-";
  const s = new Date(start).getTime();
  const e = end ? new Date(end).getTime() : Date.now();
  const ms = Math.max(0, e - s);
  if (ms < 1000) return `${ms}ms`;
  const sec = Math.floor(ms / 1000);
  if (sec < 60) return `${sec}s`;
  return `${Math.floor(sec / 60)}m ${sec % 60}s`;
}

export function RunInspectorPage({
  dict,
  runs,
  selectedRunId,
  onSelectRun,
  onOpenSandbox,
  onNavigateTab,
  onRefresh,
}: Props) {
  const ui = useUiFeedback();
  const reviewState = useReviewComments(selectedRunId);
  const [run, setRun] = useState<RunRecord | null>(null);
  const [nodeRuns, setNodeRuns] = useState<NodeRunRecord[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [sandbox, setSandbox] = useState<SandboxRecord | null>(null);
  const [events, setEvents] = useState<RunEventRecord[]>([]);
  const [progressOverview, setProgressOverview] = useState<RunProgressOverview | null>(null);
  const [capRequests, setCapRequests] = useState<CapabilityRequestItem[]>([]);
  const [subflowInvocations, setSubflowInvocations] = useState<SubflowInvocationItem[]>([]);
  const [forgeModalOpen, setForgeModalOpen] = useState(false);
  const [drawerNodeId, setDrawerNodeId] = useState<string | null>(null);

  const [runFilter, setRunFilter] = useState("");
  const [runStatusFilter, setRunStatusFilter] = useState("all");
  const [filterNode, setFilterNode] = useState<string | null>(null);
  const [categoryFilter, setCategoryFilter] = useState<string>("all");
  const [rawEventView, setRawEventView] = useState(false);

  const [activeTab, setActiveTab] = useState<
    "progress" | "events" | "manager" | "workspace" | "artifacts" | "preview" | "eval"
  >("progress");
  const [previewInfo, setPreviewInfo] = useState<RunPreviewItem | null>(null);
  const [runEval, setRunEval] = useState<RunEvaluationItem | null>(null);
  const [managerOverview, setManagerOverview] = useState<RunManagerOverview | null>(null);
  const [pauseMode, setPauseMode] = useState<PauseMode>("after_current");
  const [jumpModalFromNode, setJumpModalFromNode] = useState<string | null | undefined>(undefined);
  const [patchResumeOpen, setPatchResumeOpen] = useState(false);
  const [resumePatchJson, setResumePatchJson] = useState("{}");
  const [resumeFeedback, setResumeFeedback] = useState("");

  const [selectedArtifact, setSelectedArtifact] = useState<ArtifactRecord | null>(null);
  const [artifactText, setArtifactText] = useState<string | null>(null);
  const [showStaleArtifacts, setShowStaleArtifacts] = useState(true);

  const runStatusRef = useRef<string | null>(null);
  const activeRunIdRef = useRef<string | null>(selectedRunId);
  useEffect(() => {
    activeRunIdRef.current = selectedRunId;
  }, [selectedRunId]);
  useEffect(() => {
    runStatusRef.current = run?.id === selectedRunId ? run.status : null;
  }, [run, selectedRunId]);

  useEffect(() => {
    if (!selectedRunId && runs.length > 0) {
      onSelectRun(runs[0].id);
    }
  }, [selectedRunId, runs, onSelectRun]);

  async function loadDetail(id: string) {
    try {
      const d = await flowApi.getRunDetail(id);
      if (activeRunIdRef.current !== id) return;
      setRun(d.run);
      setNodeRuns(d.node_runs);
      setArtifacts(d.artifacts);
      setApprovals(d.approvals);
      setSandbox(d.sandbox ?? null);
      const ev = await flowApi.listEvents(id, 0);
      if (activeRunIdRef.current !== id) return;
      setEvents(ev.items);
      void flowExtApi
        .getRunProgress(id)
        .then((p) => {
          if (activeRunIdRef.current === id) setProgressOverview(p);
        })
        .catch(() => {
          if (activeRunIdRef.current === id) setProgressOverview(null);
        });
      void flowExtApi
        .listCapabilityRequests({ origin_run_id: id })
        .then((r) => {
          if (activeRunIdRef.current === id) setCapRequests(r.items);
        })
        .catch(() => {
          if (activeRunIdRef.current === id) setCapRequests([]);
        });
      void flowExtApi
        .listRunSubflows(id)
        .then((items) => {
          if (activeRunIdRef.current === id) setSubflowInvocations(items);
        })
        .catch(() => {
          if (activeRunIdRef.current === id) setSubflowInvocations([]);
        });
      if (d.run.workflow_snapshot?.workflow?.metadata?.preview?.enabled) {
        void flowExtApi
          .getRunPreview(id)
          .then((p) => {
            if (activeRunIdRef.current === id) setPreviewInfo(p);
          })
          .catch(() => {
            if (activeRunIdRef.current === id) setPreviewInfo(null);
          });
      } else {
        setPreviewInfo(null);
      }
      void flowExtApi
        .getRunEval(id)
        .then((v) => {
          if (activeRunIdRef.current === id) setRunEval(v);
        })
        .catch(() => {
          if (activeRunIdRef.current === id) setRunEval(null);
        });
      void flowExtApi
        .getRunManager(id)
        .then((m) => {
          if (activeRunIdRef.current === id) setManagerOverview(m);
        })
        .catch(() => {
          if (activeRunIdRef.current === id) setManagerOverview(null);
        });
    } catch (e) {
      if (activeRunIdRef.current === id) {
        ui.error(e instanceof Error ? e.message : String(e));
      }
    }
  }

  useEffect(() => {
    if (!selectedRunId) {
      setRun(null);
      setProgressOverview(null);
      return;
    }
    setSelectedArtifact(null);
    setArtifactText(null);
    setFilterNode(null);
    setDrawerNodeId(null);
    void loadDetail(selectedRunId);

    const ctrl = new AbortController();
    let debounceTimer: number | null = null;
    const scheduleRefresh = () => {
      if (debounceTimer !== null) return;
      debounceTimer = window.setTimeout(() => {
        debounceTimer = null;
        if (activeRunIdRef.current !== selectedRunId) return;
        void flowApi.getRunDetail(selectedRunId).then((d) => {
          if (activeRunIdRef.current !== selectedRunId) return;
          setRun(d.run);
          setNodeRuns(d.node_runs);
          setArtifacts(d.artifacts);
          setApprovals(d.approvals);
          setSandbox(d.sandbox ?? null);
        }).catch(() => {});
        void flowExtApi
          .getRunProgress(selectedRunId)
          .then((p) => {
            if (activeRunIdRef.current === selectedRunId) setProgressOverview(p);
          })
          .catch(() => {});
      }, 300);
    };

    void fetchSseStream(`/runs/${selectedRunId}/events`, {
      signal: ctrl.signal,
      onEvent: (_name, data) => {
        if (activeRunIdRef.current !== selectedRunId) return;
        if (data && typeof data === "object" && "seq" in data) {
          const parsed = data as RunEventRecord;
          setEvents((prev) => (prev.some((p) => p.seq === parsed.seq) ? prev : [...prev, parsed]));
          scheduleRefresh();
          if (parsed.event_type.startsWith("manager.")) {
            void flowExtApi
              .getRunManager(selectedRunId)
              .then((m) => {
                if (activeRunIdRef.current === selectedRunId) setManagerOverview(m);
              })
              .catch(() => {});
          }
        }
      },
    });

    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      if (runStatusRef.current && TERMINAL_STATUSES.has(runStatusRef.current)) {
        return;
      }
      void loadDetail(selectedRunId);
    }, 8000);

    return () => {
      ctrl.abort();
      window.clearInterval(timer);
      if (debounceTimer !== null) window.clearTimeout(debounceTimer);
    };
  }, [selectedRunId]);

  const liveStatuses = useMemo(() => {
    const map: Record<string, string> = {};
    const bestAttempt: Record<string, number> = {};
    for (const nr of nodeRuns) {
      const prev = bestAttempt[nr.node_id] ?? -1;
      if (nr.attempt >= prev) {
        bestAttempt[nr.node_id] = nr.attempt;
        map[nr.node_id] = nr.status;
      }
    }
    return map;
  }, [nodeRuns]);

  const selectedNodeRun = useMemo(() => {
    if (!filterNode) return null;
    return (
      nodeRuns
        .filter((nr) => nr.node_id === filterNode)
        .sort((a, b) => b.attempt - a.attempt)[0] ?? null
    );
  }, [nodeRuns, filterNode]);

  const filteredEvents = useMemo(() => {
    return events.filter((ev) => {
      if (filterNode && ev.node_id !== filterNode) return false;
      if (categoryFilter !== "all" && ev.category !== categoryFilter) return false;
      return true;
    });
  }, [events, filterNode, categoryFilter]);

  const filteredRunsList = useMemo(() => {
    const q = runFilter.trim().toLowerCase();
    return runs.filter((r) => {
      if (runStatusFilter !== "all" && r.status !== runStatusFilter) return false;
      if (!q) return true;
      return (
        r.id.toLowerCase().includes(q) ||
        r.workflow_snapshot.workflow.name.toLowerCase().includes(q) ||
        (r.work_branch || "").toLowerCase().includes(q)
      );
    });
  }, [runs, runFilter, runStatusFilter]);

  const visibleArtifacts = showStaleArtifacts ? artifacts : artifacts.filter((a) => !a.is_stale);

  async function inspectArtifact(a: ArtifactRecord) {
    setSelectedArtifact(a);
    setArtifactText(null);
    const isTextLike =
      a.media_type.startsWith("text/") ||
      a.media_type.includes("json") ||
      /\.(md|txt|json|toml|ts|tsx|rs|py|yaml|yml|log|csv|diff)$/i.test(a.relative_path);
    if (!isTextLike) return;
    try {
      const txt = await apiFetchText(`/artifacts/${a.id}/preview`);
      setArtifactText(txt);
    } catch {
      // 回退到 iframe
    }
  }

  async function downloadLogsAuthorized() {
    if (!run) return;
    try {
      const blob = await apiFetchBlob(`/runs/${run.id}/logs.txt`);
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `run-${run.id.slice(0, 8)}-logs.txt`;
      a.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleControl(action: "pause" | "resume" | "cancel" | "rerun") {
    if (!selectedRunId) return;
    try {
      if (action === "pause") {
        await flowExtApi.pauseRunWithMode(selectedRunId, pauseMode);
      } else {
        await flowApi.controlRun(selectedRunId, action);
      }
      ui.success(`已发送 ${action} 指令`);
      await loadDetail(selectedRunId);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleToggleBreakpoint(phase: "before" | "after", nodeId: string) {
    if (!run) return;
    const next = toggleRuntimeBreakpoint(run.runtime_breakpoints, phase, nodeId);
    try {
      await flowExtApi.setRunBreakpoints(run.id, next);
      ui.success(
        `已更新节点 #${nodeId} ${phase === "before" ? "前断点" : "后断点"}`,
      );
      await loadDetail(run.id);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleResumeWithPatch() {
    if (!run) return;
    let patchObj: Record<string, unknown> | undefined;
    const trimmed = resumePatchJson.trim();
    if (trimmed && trimmed !== "{}") {
      try {
        const parsed = JSON.parse(trimmed);
        if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
          ui.error("变量补丁必须是 JSON 对象");
          return;
        }
        patchObj = parsed as Record<string, unknown>;
      } catch {
        ui.error("变量补丁 JSON 无效");
        return;
      }
    }
    try {
      await flowExtApi.resumeRunWithPatch(run.id, {
        variables_patch: patchObj,
        feedback: resumeFeedback.trim() || undefined,
        node_id: filterNode || undefined,
      });
      setPatchResumeOpen(false);
      setResumeFeedback("");
      ui.success("已注入补丁并恢复运行");
      await loadDetail(run.id);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteRun() {
    if (!selectedRunId) return;
    const ok = await ui.confirm({
      title: dict.deleteRun,
      message: "确定删除该 Run 及其运行记录和工作区产物？此操作不可撤销。",
      danger: true,
    });
    if (!ok) return;
    try {
      await flowApi.deleteRun(selectedRunId);
      ui.success("Run 已删除");
      onRefresh();
      const remaining = runs.find((r) => r.id !== selectedRunId);
      if (remaining) {
        onSelectRun(remaining.id);
      } else {
        setRun(null);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleNodeAction(kind: "pass" | "retry" | "rerunFrom") {
    if (!selectedRunId || !filterNode) return;
    try {
      if (kind === "pass") await flowApi.passRunNode(selectedRunId, filterNode, "UI 人工放行");
      if (kind === "retry") await flowApi.retryRunNode(selectedRunId, filterNode, "UI 单节点重试");
      if (kind === "rerunFrom") await flowApi.rerunFromNode(selectedRunId, filterNode, "UI 从该节点重跑");
      ui.success("节点控制操作已执行");
      await loadDetail(selectedRunId);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  const gateResult = selectedNodeRun?.gate_result ?? undefined;
  const legacyShellGate = selectedNodeRun?.outputs?.gate_result as
    | { passed?: boolean; results?: Array<{ name: string; command: string; exit_code: number; passed: boolean }> }
    | undefined;

  return (
    <div style={{ display: "grid", gridTemplateColumns: "260px 1fr", gap: "0.85rem", alignItems: "start" }}>
      {/* 左侧 Run 列表筛选面板 */}
      <aside className="zf-card" style={{ display: "grid", gap: "0.55rem", maxHeight: "calc(100vh - 110px)", overflowY: "auto" }}>
        <strong style={{ fontSize: "0.9rem" }}>运行实例 ({filteredRunsList.length})</strong>
        <input
          className="zf-input"
          style={{ fontSize: "0.78rem" }}
          placeholder="搜索 ID / 名称 / 分支..."
          value={runFilter}
          onChange={(e) => setRunFilter(e.target.value)}
        />
        <select
          className="zf-select"
          style={{ fontSize: "0.78rem" }}
          value={runStatusFilter}
          onChange={(e) => setRunStatusFilter(e.target.value)}
        >
          <option value="all">全部状态</option>
          <option value="queued">queued</option>
          <option value="running">running</option>
          <option value="paused">paused</option>
          <option value="waiting_input">waiting_input</option>
          <option value="waiting_approval">waiting_approval</option>
          <option value="waiting_capability">waiting_capability</option>
          <option value="waiting_subflow">waiting_subflow</option>
          <option value="succeeded">succeeded</option>
          <option value="failed">failed</option>
          <option value="cancelled">cancelled</option>
        </select>
        <div style={{ display: "grid", gap: "0.35rem" }}>
          {filteredRunsList.slice(0, 40).map((r) => (
            <button
              key={r.id}
              className={`zf-btn ${r.id === selectedRunId ? "zf-btn-primary" : ""}`}
              style={{
                justifyContent: "space-between",
                flexDirection: "column",
                alignItems: "stretch",
                textAlign: "left",
                padding: "0.45rem 0.6rem",
              }}
              onClick={() => onSelectRun(r.id)}
            >
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem", fontWeight: 600 }}>
                <span>{r.workflow_snapshot.workflow.name}</span>
                <span style={{ opacity: 0.85 }}>{r.status}</span>
              </div>
              <div style={{ fontSize: "0.71rem", opacity: 0.78, marginTop: 2, fontFamily: "var(--font-mono)" }}>
                #{r.id.slice(0, 8)} {r.work_branch ? `· ${r.work_branch}` : ""}
              </div>
            </button>
          ))}
        </div>
      </aside>

      {/* 右侧选定 Run 详情区 */}
      <div style={{ display: "grid", gap: "0.85rem", minWidth: 0 }}>
        {run ? (
          <>
            <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
              <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
                <strong style={{ fontSize: "1rem" }}>{run.workflow_snapshot.workflow.name}</strong>
                <span className="zf-badge">{run.status}</span>
                <span className="zf-badge">⏱ {formatDurationMs(run.started_at, run.finished_at)}</span>
                <span className="zf-badge">
                  Tokens: {(run.usage_totals?.input_tokens ?? 0) + (run.usage_totals?.output_tokens ?? 0)} (${(run.usage_totals?.cost_usd ?? 0).toFixed(4)})
                </span>
                {run.work_branch && <span className="zf-badge">git: {run.work_branch}</span>}
                {sandbox && (
                  <button
                    className="zf-btn"
                    style={{ padding: "0.14rem 0.5rem", fontSize: "0.73rem" }}
                    onClick={() => onOpenSandbox?.(sandbox.id)}
                  >
                    沙盒: {sandbox.driver} ({sandbox.mode}) · {sandbox.status} ↗
                  </button>
                )}
              </div>

              {(run.status === "waiting_capability" || capRequests.length > 0) && (
                <div
                  style={{
                    padding: "0.6rem 0.75rem",
                    borderRadius: 8,
                    border: "1px solid var(--accent-primary)",
                    background: "var(--bg-subtle)",
                    display: "grid",
                    gap: "0.45rem",
                    fontSize: "0.82rem",
                  }}
                >
                  <div>
                    <strong>{dict.waitingCapabilityStatus}: </strong>
                    {dict.waitingCapabilityBanner}
                  </div>
                  <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
                    {capRequests.map((req) => (
                      <div key={req.id} style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <span className="zf-badge">{req.title} ({req.status})</span>
                        {req.forge_run_id && (
                          <button
                            className="zf-btn zf-btn-primary"
                            style={{ padding: "0.15rem 0.5rem", fontSize: "0.74rem" }}
                            onClick={() => onSelectRun(req.forge_run_id!)}
                          >
                            {dict.openForgeRunBtn} #{req.forge_run_id.slice(0, 8)} ↗
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {(run.status === "waiting_subflow" || subflowInvocations.length > 0) && (
                <div
                  style={{
                    padding: "0.6rem 0.75rem",
                    borderRadius: 8,
                    border: "1px solid var(--accent-primary)",
                    background: "var(--bg-subtle)",
                    display: "grid",
                    gap: "0.45rem",
                    fontSize: "0.82rem",
                  }}
                >
                  <div>
                    <strong>{dict.waitingSubflowStatus}: </strong>
                    {dict.waitingSubflowBanner}
                  </div>
                  <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
                    {subflowInvocations.map((sf) => (
                      <div key={sf.id} style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <span className="zf-badge">
                          {sf.child_workflow_key} ({sf.status} · {sf.source_kind})
                        </span>
                        <button
                          className="zf-btn zf-btn-primary"
                          style={{ padding: "0.15rem 0.5rem", fontSize: "0.74rem" }}
                          onClick={() => onSelectRun(sf.child_run_id)}
                        >
                          {dict.openChildRunBtn} #{sf.child_run_id.slice(0, 8)} ↗
                        </button>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center" }}>
                <select
                  className="zf-select"
                  style={{ width: "auto", fontSize: "0.78rem" }}
                  value={pauseMode}
                  onChange={(e) => setPauseMode(e.target.value as PauseMode)}
                  title="暂停策略"
                >
                  <option value="after_current">{dict.pauseAfterCurrent}</option>
                  <option value="immediate">{dict.pauseImmediate}</option>
                </select>
                <button className="zf-btn" onClick={() => void handleControl("pause")}>{dict.pause}</button>
                <button className="zf-btn" onClick={() => void handleControl("resume")}>{dict.resume}</button>
                <button
                  className="zf-btn"
                  onClick={() => setPatchResumeOpen((v) => !v)}
                >
                  {dict.resumeWithPatch}
                </button>
                <button
                  className="zf-btn"
                  onClick={() => setJumpModalFromNode(filterNode || null)}
                >
                  {dict.jumpBackAction}
                </button>
                <button
                  className="zf-btn"
                  onClick={() => setForgeModalOpen(true)}
                >
                  {dict.requestToolForgeBtn}
                </button>
                <button
                  className="zf-btn"
                  onClick={() =>
                    void flowExtApi.takeoverRun(run.id).then(() => loadDetail(run.id)).then(() => ui.info("已接管暂停")).catch((e) => ui.error(String(e)))
                  }
                >
                  接管暂停
                </button>
                <button
                  className="zf-btn"
                  onClick={() =>
                    void flowExtApi.releaseRun(run.id).then(() => loadDetail(run.id)).then(() => ui.success("已移交自动续跑")).catch((e) => ui.error(String(e)))
                  }
                >
                  交还续跑
                </button>
                <button className="zf-btn" onClick={() => void handleControl("cancel")}>{dict.cancel}</button>
                <button className="zf-btn zf-btn-primary" onClick={() => void handleControl("rerun")}>{dict.rerun}</button>
                <button className="zf-btn" onClick={() => void downloadLogsAuthorized()}>{dict.downloadLogs}</button>
                <button className="zf-btn zf-btn-danger" onClick={() => void handleDeleteRun()}>{dict.deleteRun}</button>
              </div>

              {run.error && (
                <div style={{ padding: "0.55rem 0.75rem", borderRadius: 6, background: "var(--status-danger-soft)", border: "1px solid var(--status-danger)", fontSize: "0.82rem", color: "var(--status-danger)" }}>
                  <strong>运行失败原因：</strong> {run.error}
                </div>
              )}

              {patchResumeOpen && (
                <div style={{ padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: "0.45rem" }}>
                  <div style={{ fontSize: "0.8rem", fontWeight: 600 }}>带变量补丁与人工指引恢复 Run</div>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" }}>
                    <input
                      className="zf-input"
                      placeholder="补充人工指引 (写入 human_guidance，可选)"
                      value={resumeFeedback}
                      onChange={(e) => setResumeFeedback(e.target.value)}
                    />
                    <input
                      className="zf-input"
                      style={{ fontFamily: "var(--font-mono)" }}
                      placeholder='变量补丁 JSON，例如 {"retry_hint": "v2"}'
                      value={resumePatchJson}
                      onChange={(e) => setResumePatchJson(e.target.value)}
                    />
                  </div>
                  <div style={{ display: "flex", gap: 6, justifyContent: "flex-end" }}>
                    <button className="zf-btn" onClick={() => setPatchResumeOpen(false)}>取消</button>
                    <button className="zf-btn zf-btn-primary" onClick={() => void handleResumeWithPatch()}>
                      确认注入并恢复
                    </button>
                  </div>
                </div>
              )}
            </div>

            <NodeInteractionPanel
              run={run}
              approvals={approvals}
              ir={run.workflow_snapshot.workflow}
              reviewComments={reviewState.comments}
              onClearReviewComments={reviewState.clearComments}
              onDone={async () => {
                await loadDetail(run.id);
                onRefresh();
              }}
              onNotify={{ success: ui.success, error: ui.error }}
            />

            <FlowCanvas
              ir={run.workflow_snapshot.workflow}
              liveStatuses={liveStatuses}
              breakpoints={run.runtime_breakpoints}
              selectedNodeId={filterNode}
              height={320}
              onSelectNode={(nid) => setFilterNode(nid?.replace(/^finally::/, "") ?? null)}
            />

            {filterNode && (
              <div className="zf-card" style={{ display: "grid", gap: "0.55rem", borderColor: "var(--accent-amber)" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: "0.5rem" }}>
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <strong>节点下钻: #{filterNode}</strong>
                    {selectedNodeRun && (
                      <>
                        <span className="zf-badge">{selectedNodeRun.status}</span>
                        <span className="zf-badge">attempt #{selectedNodeRun.attempt}</span>
                        <span className="zf-badge">rework {selectedNodeRun.rework_count}</span>
                        {selectedNodeRun.interaction_phase && (
                          <span className="zf-badge">phase: {selectedNodeRun.interaction_phase}</span>
                        )}
                        {selectedNodeRun.git_head_sha && (
                          <span className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>
                            git {selectedNodeRun.git_head_sha.slice(0, 8)}
                          </span>
                        )}
                      </>
                    )}
                  </div>
                  <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
                    {liveStatuses[filterNode] === "failed" && (
                      <button className="zf-btn zf-btn-primary" onClick={() => void handleNodeAction("pass")}>
                        {dict.passNode}
                      </button>
                    )}
                    <button
                      className={`zf-btn ${run.runtime_breakpoints?.before?.includes(filterNode) ? "zf-btn-primary" : ""}`}
                      onClick={() => void handleToggleBreakpoint("before", filterNode)}
                    >
                      {dict.breakpointBefore}
                    </button>
                    <button
                      className={`zf-btn ${run.runtime_breakpoints?.after?.includes(filterNode) ? "zf-btn-primary" : ""}`}
                      onClick={() => void handleToggleBreakpoint("after", filterNode)}
                    >
                      {dict.breakpointAfter}
                    </button>
                    <button className="zf-btn" onClick={() => setJumpModalFromNode(filterNode)}>
                      {dict.jumpBackAction}
                    </button>
                    <button className="zf-btn" onClick={() => void handleNodeAction("retry")}>{dict.retryNode}</button>
                    <button className="zf-btn" onClick={() => void handleNodeAction("rerunFrom")}>{dict.rerunFromNode}</button>
                    <button className="zf-btn" onClick={() => setFilterNode(null)}>清除过滤</button>
                  </div>
                </div>
                {selectedNodeRun?.error && (
                  <div style={{ fontSize: "0.8rem", color: "var(--status-danger)" }}>
                    <strong>节点错误：</strong> {selectedNodeRun.error}
                  </div>
                )}
                {gateResult && (
                  <div style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                    <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                      {gateResult.decision && (
                        <span className="zf-badge">Gate: {gateResult.decision}</span>
                      )}
                      {gateResult.route && (
                        <span className="zf-badge">route: {gateResult.route}</span>
                      )}
                      {gateResult.jump_to && (
                        <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>
                          jump_to: {gateResult.jump_to}
                        </span>
                      )}
                      {gateResult.reason && <span>{gateResult.reason}</span>}
                    </div>
                  </div>
                )}
                {legacyShellGate?.results && legacyShellGate.results.length > 0 && (
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {legacyShellGate.results.map((gr, gi) => (
                      <span
                        key={gi}
                        className="zf-badge"
                        style={{
                          borderColor: gr.passed ? "var(--status-success)" : "var(--status-danger)",
                          color: gr.passed ? "var(--status-success)" : "var(--status-danger)",
                        }}
                      >
                        Gate {gr.name}: {gr.passed ? "PASS" : `FAIL (${gr.exit_code})`}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            )}

            {jumpModalFromNode !== undefined && (
              <JumpBackModal
                run={run}
                fromNodeId={jumpModalFromNode}
                reviewComments={reviewState.comments}
                onClearReviewComments={reviewState.clearComments}
                onClose={() => setJumpModalFromNode(undefined)}
                onJumped={async (deferred) => {
                  ui.success(deferred ? "已登记延迟跳转请求，将在当前节点暂停后回跳" : "已重置下游子图并入队重跑");
                  await loadDetail(run.id);
                  onRefresh();
                }}
                onError={ui.error}
              />
            )}

            {/* 底部视图切换 */}
            <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
              <button className={`zf-btn ${activeTab === "progress" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("progress")}>
                {dict.progressTab}
                {progressOverview ? ` (${progressOverview.completed_nodes}/${progressOverview.total_nodes})` : ""}
              </button>
              <button className={`zf-btn ${activeTab === "events" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("events")}>
                {dict.rawEventsTab} ({filteredEvents.length})
              </button>
              <button className={`zf-btn ${activeTab === "manager" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("manager")}>
                {dict.managerAgent}
                {managerOverview?.manager_spec?.enabled
                  ? ` (${managerOverview.summary.total_interventions}/${managerOverview.summary.total_reports})`
                  : ""}
              </button>
              <button className={`zf-btn ${activeTab === "workspace" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("workspace")}>
                {dict.workspaceTab}
              </button>
              <button className={`zf-btn ${activeTab === "artifacts" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("artifacts")}>
                运行产物与预览 ({artifacts.length})
              </button>
              <button className={`zf-btn ${activeTab === "preview" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("preview")}>
                前端站点预览 {previewInfo?.status === "ready" ? "●" : ""}
              </button>
              <button className={`zf-btn ${activeTab === "eval" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("eval")}>
                运行评估 (Eval) {runEval ? `· ${runEval.overall_score}分` : ""}
              </button>
            </div>

            {activeTab === "progress" && (
              <RunMacroProgressView
                dict={dict}
                progress={progressOverview}
                selectedNodeId={drawerNodeId}
                workflowIr={run.workflow_snapshot.workflow}
                nodeRuns={nodeRuns}
                runName={run.workflow_snapshot.workflow.name}
                runStartedAt={run.started_at}
                runFinishedAt={run.finished_at}
                managerOverview={managerOverview}
                reviewComments={reviewState.comments}
                onClearReviewComments={reviewState.clearComments}
                onSelectNode={(nid) => setDrawerNodeId(nid)}
                onOpenSandbox={onOpenSandbox}
                onNavigateTab={onNavigateTab}
                onOpenLogs={() => void downloadLogsAuthorized()}
                onInspectArtifact={(a) => {
                  setActiveTab("artifacts");
                  void inspectArtifact(a);
                }}
              />
            )}

            {activeTab === "events" && (
              <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
                <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
                  {["all", "lifecycle", "model", "tool", "usage", "control", "log"].map((c) => (
                    <button
                      key={c}
                      className={`zf-btn ${categoryFilter === c ? "zf-btn-primary" : ""}`}
                      style={{ padding: "0.22rem 0.6rem", fontSize: "0.75rem" }}
                      onClick={() => setCategoryFilter(c)}
                    >
                      {c}
                    </button>
                  ))}
                  <button
                    className="zf-btn"
                    style={{ marginLeft: "auto", fontSize: "0.75rem" }}
                    onClick={() => setRawEventView((r) => !r)}
                  >
                    {rawEventView ? "结构化视图" : "原始 JSON"}
                  </button>
                </div>
                <div style={{ maxHeight: 380, overflowY: "auto", fontFamily: "var(--font-mono)", fontSize: "0.76rem", display: "grid", gap: 4 }}>
                  {filteredEvents.map((ev) => (
                    <div
                      key={ev.seq}
                      style={{
                        borderBottom: "1px solid var(--border-subtle)",
                        padding: "0.3rem 0.25rem",
                        display: "grid",
                        gap: 2,
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                        <div>
                          <span style={{ color: "var(--accent-amber)" }}>#{ev.seq}</span>{" "}
                          <span className="zf-badge" style={{ fontSize: "0.68rem", padding: "0 0.35rem" }}>{ev.category}</span>{" "}
                          {ev.stream && <span className="zf-badge" style={{ fontSize: "0.66rem", padding: "0 0.3rem" }}>{ev.stream}</span>}{" "}
                          {ev.truncated && (
                            <span className="zf-badge" style={{ fontSize: "0.66rem", color: "var(--status-warning)", borderColor: "var(--status-warning)" }}>
                              {dict.nodeTruncatedBadge}
                            </span>
                          )}{" "}
                          <strong>{ev.event_type}</strong>
                          {ev.node_id && <span style={{ color: "var(--text-muted)" }}> [{ev.node_id}{ev.attempt != null ? `#${ev.attempt}` : ""}]</span>}
                        </div>
                        <span style={{ color: "var(--text-muted)", fontSize: "0.69rem" }}>
                          {new Date(ev.created_at).toLocaleTimeString([], { hour12: false })}
                        </span>
                      </div>
                      <div style={{ color: "var(--text-muted)", wordBreak: "break-word" }}>
                        {rawEventView ? JSON.stringify(ev.payload) : JSON.stringify(ev.payload).slice(0, 260)}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}

            {activeTab === "manager" && (
              <RunManagerPanel
                dict={dict}
                runId={run.id}
                overview={managerOverview}
                onSelectRun={onSelectRun}
              />
            )}

            {activeTab === "workspace" && (
              sandbox?.status === "destroyed" ||
              (sandbox?.mode === "ephemeral" &&
                (run.status === "succeeded" || run.status === "failed" || run.status === "cancelled")) ? (
                <div className="zf-card" style={{ color: "var(--text-muted)", fontSize: "0.86rem" }}>
                  {dict.workspaceDestroyedHint}
                </div>
              ) : (
                <WorkspacePane
                  kind="run"
                  targetId={run.id}
                  reviewComments={reviewState.comments}
                  onAddReviewComment={reviewState.addComment}
                  onRemoveReviewComment={reviewState.removeComment}
                  onClearReviewComments={reviewState.clearComments}
                />
              )
            )}

            {activeTab === "artifacts" && (
              <div style={{ display: "grid", gridTemplateColumns: "310px 1fr", gap: "0.75rem" }}>
                <div className="zf-card" style={{ display: "grid", gap: "0.45rem", alignContent: "start" }}>
                  <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem", color: "var(--text-muted)" }}>
                    <input
                      type="checkbox"
                      checked={showStaleArtifacts}
                      onChange={(e) => setShowStaleArtifacts(e.target.checked)}
                    />
                    显示已过期 (Stale) 历史产物
                  </label>
                  {visibleArtifacts.length === 0 && (
                    <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>尚无产物文件</div>
                  )}
                  {visibleArtifacts.map((a) => (
                    <button
                      key={a.id}
                      className={`zf-btn ${selectedArtifact?.id === a.id ? "zf-btn-primary" : ""}`}
                      style={{ justifyContent: "space-between", opacity: a.is_stale ? 0.65 : 1, textAlign: "left" }}
                      onClick={() => void inspectArtifact(a)}
                    >
                      <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                        {a.name} ({a.relative_path})
                      </span>
                      <span style={{ fontSize: "0.7rem" }}>
                        {a.is_stale ? dict.staleArtifact : `${a.size_bytes}B`}
                      </span>
                    </button>
                  ))}
                </div>
                <div className="zf-card" style={{ display: "grid", gap: "0.5rem" }}>
                  {selectedArtifact ? (
                    <>
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                        <code style={{ fontFamily: "var(--font-mono)" }}>
                          {selectedArtifact.relative_path} · {selectedArtifact.media_type}
                        </code>
                        <a
                          className="zf-btn"
                          href={flowApi.artifactDownloadUrl(selectedArtifact.id)}
                          download={selectedArtifact.name}
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          下载
                        </a>
                      </div>
                      {artifactText !== null ? (
                        selectedArtifact.relative_path.endsWith(".md") ? (
                          <div style={{ maxHeight: 420, overflowY: "auto", padding: "0.5rem", background: "var(--bg-subtle)", borderRadius: 6 }}>
                            <RichMarkdown text={artifactText} />
                          </div>
                        ) : (
                          <pre style={{ margin: 0, padding: "0.7rem", background: "var(--bg-subtle)", borderRadius: 6, maxHeight: 420, overflow: "auto", fontFamily: "var(--font-mono)", fontSize: "0.78rem" }}>
                            {artifactText}
                          </pre>
                        )
                      ) : (
                        <iframe
                          title="artifact-preview"
                          src={flowApi.artifactPreviewUrl(selectedArtifact.id)}
                          sandbox=""
                          style={{ width: "100%", height: 400, border: "1px solid var(--border-subtle)", borderRadius: 6, background: "#fff" }}
                        />
                      )}
                    </>
                  ) : (
                    <div style={{ color: "var(--text-muted)", fontSize: "0.84rem" }}>从左侧选择一个运行产物以预览内容或下载。</div>
                  )}
                </div>
              </div>
            )}

            {activeTab === "preview" && (
              <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
                {previewInfo ? (
                  <>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
                      <span>
                        <strong>静态站点预览：</strong>
                        <span className="zf-badge">{previewInfo.status}</span> · 目录 {previewInfo.source_path} · {previewInfo.file_count} 文件
                      </span>
                      <div style={{ display: "flex", gap: 6 }}>
                        <a className="zf-btn zf-btn-primary" href={previewInfo.preview_url} target="_blank" rel="noopener noreferrer">
                          新窗口打开预览 ↗
                        </a>
                        <button
                          className="zf-btn zf-btn-danger"
                          onClick={() =>
                            void flowExtApi.stopRunPreview(run.id).then(() => loadDetail(run.id)).then(() => ui.info("已停止预览")).catch((e) => ui.error(String(e)))
                          }
                        >
                          停止预览
                        </button>
                      </div>
                    </div>
                    {previewInfo.status === "ready" && (
                      <iframe
                        title="static-site-preview"
                        src={previewInfo.preview_url}
                        sandbox="allow-scripts allow-forms"
                        style={{ width: "100%", height: 460, border: "1px solid var(--border-subtle)", borderRadius: 8, background: "#fff" }}
                      />
                    )}
                  </>
                ) : (
                  <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
                    此 Run 尚未归档静态前端预览（在工作流 Studio 设置中开启 `metadata.preview` 后运行完成即可自动发布）。
                  </div>
                )}
              </div>
            )}

            {activeTab === "eval" && (
              <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong>Run 后自动评估与改进建议</strong>
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      void flowExtApi
                        .evaluateRunNow(run.id)
                        .then((ev) => {
                          setRunEval(ev);
                          ui.success("已完成六维评估");
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    立即重新评估
                  </button>
                </div>
                {runEval ? (
                  <>
                    <div style={{ display: "flex", gap: "0.75rem", alignItems: "center", flexWrap: "wrap" }}>
                      <span className="zf-badge" style={{ fontSize: "0.95rem", borderColor: "var(--accent-primary)" }}>
                        总分 {runEval.overall_score} · {runEval.grade}
                      </span>
                      <span style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>{runEval.summary}</span>
                    </div>
                    <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: "0.55rem" }}>
                      {Object.values(runEval.dimensions_json || {}).map((dim) => (
                        <div key={dim.key} style={{ padding: "0.55rem", borderRadius: 8, border: "1px solid var(--border-subtle)" }}>
                          <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.82rem" }}>
                            <span>{dim.label}</span>
                            <strong>{dim.score}</strong>
                          </div>
                          <div style={{ height: 6, background: "var(--bg-subtle)", borderRadius: 4, marginTop: 4, overflow: "hidden" }}>
                            <div style={{ width: `${dim.score}%`, height: "100%", background: "var(--accent-primary)" }} />
                          </div>
                        </div>
                      ))}
                    </div>
                    <div style={{ display: "grid", gap: "0.45rem" }}>
                      <strong>可采纳改进提案 ({runEval.recommendations_json.length})</strong>
                      {runEval.recommendations_json.map((rec) => {
                        const isApplied = Boolean(
                          rec.applied || (runEval.applied_recommendations_json ?? []).includes(rec.id),
                        );
                        return (
                        <div key={rec.id} style={{ padding: "0.65rem", border: "1px solid var(--border-subtle)", borderRadius: 8, display: "grid", gap: 6 }}>
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                            <div>
                              <span className="zf-badge" style={{ marginRight: 6 }}>{rec.target_kind}:{rec.target_key}</span>
                              <strong style={{ fontSize: "0.84rem" }}>{rec.title}</strong>
                              <div style={{ fontSize: "0.77rem", color: "var(--text-muted)", marginTop: 2 }}>{rec.rationale}</div>
                            </div>
                            <button
                              className={`zf-btn ${isApplied ? "" : "zf-btn-primary"}`}
                              disabled={isApplied}
                              onClick={() =>
                                void flowExtApi
                                  .applyEvalRec(run.id, rec.id)
                                  .then((ev) => {
                                    setRunEval(ev);
                                    ui.success("已采纳并生成对应进化提案");
                                  })
                                  .catch((e) => ui.error(String(e)))
                              }
                            >
                              {isApplied ? "已采纳 ✓" : "一键生成进化提案"}
                            </button>
                          </div>
                          {rec.patch_preview && <DiffViewer diffText={rec.patch_preview} />}
                        </div>
                        );
                      })}
                    </div>
                  </>
                ) : (
                  <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>尚未产生评估报告，可点击右上角按钮立即触发 6 维评估。</div>
                )}
              </div>
            )}
            <RunCheckpointForkPanel runId={run.id} onForked={onSelectRun} />
          </>
        ) : (
          <div className="zf-card" style={{ color: "var(--text-muted)" }}>暂无运行实例，请从左侧选择或去 Studio 触发运行。</div>
        )}
      </div>
      {forgeModalOpen && run && (
        <ToolForgeModal
          dict={dict}
          projectId={run.project_id ?? null}
          originRunId={run.id}
          originNodeId={filterNode}
          onClose={() => setForgeModalOpen(false)}
          onCreated={(forgeRunId) => {
            void loadDetail(run.id);
            onSelectRun(forgeRunId);
          }}
        />
      )}
    </div>
  );
}
