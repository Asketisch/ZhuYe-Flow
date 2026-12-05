import { useEffect, useMemo, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { FlowCanvas } from "../components/FlowCanvas";
import { WorkspacePane } from "../components/WorkspacePane";
import type { I18nDict } from "../i18n/translations";
import type {
  ApprovalRecord,
  ArtifactRecord,
  NodeRunRecord,
  RunEventRecord,
  RunRecord,
  SandboxRecord,
} from "../types/flow";
import type { RunEvaluationItem, RunPreviewItem } from "../types/flowExt";

interface Props {
  dict: I18nDict;
  runs: RunRecord[];
  selectedRunId: string | null;
  onSelectRun: (runId: string) => void;
  onRefresh: () => void;
}

export function RunInspectorPage({ dict, runs, selectedRunId, onSelectRun, onRefresh }: Props) {
  const [run, setRun] = useState<RunRecord | null>(null);
  const [nodeRuns, setNodeRuns] = useState<NodeRunRecord[]>([]);
  const [artifacts, setArtifacts] = useState<ArtifactRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [sandbox, setSandbox] = useState<SandboxRecord | null>(null);
  const [events, setEvents] = useState<RunEventRecord[]>([]);
  const [filterNode, setFilterNode] = useState<string | null>(null);
  const [categoryFilter, setCategoryFilter] = useState<string>("all");
  const [activeTab, setActiveTab] = useState<"events" | "workspace" | "artifacts" | "preview" | "eval">("events");
  const [previewInfo, setPreviewInfo] = useState<RunPreviewItem | null>(null);
  const [runEval, setRunEval] = useState<RunEvaluationItem | null>(null);
  const [inlineFeedback, setInlineFeedback] = useState<string>("");
  const [previewArtifactId, setPreviewArtifactId] = useState<string | null>(null);
  const [msg, setMsg] = useState<string | null>(null);

  useEffect(() => {
    if (!selectedRunId && runs.length > 0) {
      onSelectRun(runs[0].id);
    }
  }, [selectedRunId, runs, onSelectRun]);

  async function loadDetail(id: string) {
    try {
      const d = await flowApi.getRunDetail(id);
      setRun(d.run);
      setNodeRuns(d.node_runs);
      setArtifacts(d.artifacts);
      setApprovals(d.approvals);
      setSandbox(d.sandbox ?? null);
      const ev = await flowApi.listEvents(id, 0);
      setEvents(ev.items);
      void flowExtApi.getRunPreview(id).then(setPreviewInfo).catch(() => setPreviewInfo(null));
      void flowExtApi.getRunEval(id).then(setRunEval).catch(() => setRunEval(null));
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    if (!selectedRunId) return;
    setPreviewArtifactId(null);
    void loadDetail(selectedRunId);

    const es = new EventSource(flowApi.eventStreamUrl(selectedRunId));
    es.onmessage = (ev) => {
      try {
        const parsed = JSON.parse(ev.data) as RunEventRecord;
        setEvents((prev) => (prev.some((p) => p.seq === parsed.seq) ? prev : [...prev, parsed]));
        void flowApi.getRunDetail(selectedRunId).then((d) => {
          setRun(d.run);
          setNodeRuns(d.node_runs);
          setArtifacts(d.artifacts);
          setApprovals(d.approvals);
          setSandbox(d.sandbox ?? null);
        });
      } catch {
        // 忽略心跳事件
      }
    };
    const timer = setInterval(() => void loadDetail(selectedRunId), 3000);
    return () => {
      es.close();
      clearInterval(timer);
    };
  }, [selectedRunId]);

  const liveStatuses = useMemo(() => {
    const map: Record<string, string> = {};
    for (const nr of nodeRuns) {
      map[nr.node_id] = nr.status;
    }
    return map;
  }, [nodeRuns]);

  const snapshotWorkflow = useMemo(
    () => run?.workflow_snapshot?.workflow ?? null,
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [run?.id, run?.workflow_revision],
  );

  const selectedRawNodeId = filterNode?.startsWith("finally::")
    ? filterNode.slice("finally::".length)
    : filterNode;
  const selectedNodeStatus = selectedRawNodeId ? liveStatuses[selectedRawNodeId] : undefined;

  const filteredEvents = events.filter((e) => {
    if (selectedRawNodeId && e.node_id !== selectedRawNodeId) return false;
    if (categoryFilter !== "all" && e.category !== categoryFilter) return false;
    return true;
  });

  async function control(action: "pause" | "resume" | "cancel" | "rerun") {
    if (!run) return;
    try {
      await flowApi.controlRun(run.id, action);
      setMsg(`已执行 ${action}`);
      onRefresh();
      await loadDetail(run.id);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteRun() {
    if (!run) return;
    try {
      await flowApi.deleteRun(run.id);
      setMsg("Run 记录及即用沙盒已删除");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleNodeAction(kind: "pass" | "retry" | "rerun_from") {
    if (!run || !selectedRawNodeId) return;
    try {
      if (kind === "pass") {
        await flowApi.passRunNode(run.id, selectedRawNodeId, inlineFeedback || undefined);
      } else if (kind === "retry") {
        await flowApi.retryRunNode(run.id, selectedRawNodeId, inlineFeedback || undefined);
      } else {
        await flowApi.rerunFromNode(run.id, selectedRawNodeId, inlineFeedback || undefined);
      }
      setInlineFeedback("");
      setMsg(`已针对节点 ${selectedRawNodeId} 发起 ${kind}`);
      await loadDetail(run.id);
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleInlineApproval(approve: boolean) {
    if (!run) return;
    try {
      if (approve) await flowApi.approveRun(run.id, inlineFeedback || undefined);
      else await flowApi.rejectRun(run.id, inlineFeedback || undefined);
      setInlineFeedback("");
      setMsg(approve ? "已批准继续执行" : "已驳回并触发返工/取消");
      await loadDetail(run.id);
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.6rem", alignItems: "center" }}>
        <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
          <select
            className="zf-select"
            style={{ width: 270 }}
            value={selectedRunId || ""}
            onChange={(e) => onSelectRun(e.target.value)}
          >
            {runs.map((r) => (
              <option key={r.id} value={r.id}>
                [{r.status}] {r.workflow_snapshot?.workflow?.name || r.id.slice(0, 8)} · #{r.id.slice(0, 8)}
              </option>
            ))}
          </select>
          {run && (
            <>
              <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>
                {run.status} · {(run.usage_totals?.input_tokens ?? 0) + (run.usage_totals?.output_tokens ?? 0)} tokens
              </span>
              {run.work_branch && (
                <span className="zf-badge" style={{ fontFamily: "ui-monospace, monospace" }}>
                  {run.base_branch || "HEAD"} → {run.work_branch}
                  {run.git_commit_sha ? ` @ ${run.git_commit_sha.slice(0, 7)}` : ""}
                </span>
              )}
            </>
          )}
        </div>
        {run && (
          <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
            <button className="zf-btn" onClick={() => control("pause")}>{dict.pause}</button>
            <button className="zf-btn" onClick={() => control("resume")}>{dict.resume}</button>
            <button className="zf-btn" onClick={() => void flowExtApi.takeoverRun(run.id).then(() => { setMsg("已人工接管工作区"); void loadDetail(run.id); })}>接管调试</button>
            <button className="zf-btn" onClick={() => void flowExtApi.releaseRun(run.id).then(() => { setMsg("已交还引擎续跑"); void loadDetail(run.id); })}>交还续跑</button>
            <button className="zf-btn zf-btn-danger" onClick={() => control("cancel")}>{dict.cancel}</button>
            <button className="zf-btn zf-btn-primary" onClick={() => control("rerun")}>{dict.rerun}</button>
            <a className="zf-btn" href={flowApi.runLogsUrl(run.id)} target="_blank" rel="noreferrer">{dict.downloadLogs}</a>
            <button className="zf-btn zf-btn-danger" onClick={handleDeleteRun}>{dict.deleteRun}</button>
          </div>
        )}
      </div>

      {msg && <div className="zf-card" style={{ fontSize: "0.84rem", color: "var(--accent-amber)" }}>{msg}</div>}

      {approvals.some((a) => a.status === "pending") && (
        <div className="zf-card" style={{ borderColor: "var(--status-warning)", display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.6rem", alignItems: "center" }}>
          <div style={{ color: "var(--status-warning)", fontSize: "0.86rem" }}>
            正在等待人工确认关口：{approvals.find((a) => a.status === "pending")?.prompt || "请检查输出与工作区改动"}
          </div>
          <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
            <input
              className="zf-input"
              style={{ width: 220 }}
              value={inlineFeedback}
              onChange={(e) => setInlineFeedback(e.target.value)}
              placeholder="可选批注或返工说明..."
            />
            <button className="zf-btn zf-btn-primary" onClick={() => handleInlineApproval(true)}>{dict.approve}</button>
            <button className="zf-btn zf-btn-danger" onClick={() => handleInlineApproval(false)}>{dict.reject}</button>
          </div>
        </div>
      )}

      {sandbox && (
        <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: "0.5rem", fontSize: "0.82rem" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "0.5rem", flexWrap: "wrap" }}>
            <span className="zf-badge" style={{ color: "var(--accent-amber)", borderColor: "var(--accent-amber)" }}>
              {sandbox.mode === "persistent" ? dict.sandboxPersistent : dict.sandboxEphemeral}
            </span>
            <span className="zf-badge">driver: {sandbox.driver}</span>
            <span className="zf-badge">status: {sandbox.status}</span>
            {sandbox.container_name && <span className="zf-badge">container: {sandbox.container_name}</span>}
          </div>
          <div style={{ color: "var(--text-muted)", wordBreak: "break-all" }}>
            {sandbox.workspace_path || "-"}
            {sandbox.destroyed_at ? ` · 已自动销毁于 ${sandbox.destroyed_at.slice(0, 19)}` : ""}
          </div>
        </div>
      )}

      {snapshotWorkflow && (
        <FlowCanvas
          ir={snapshotWorkflow}
          liveStatuses={liveStatuses}
          height={340}
          selectedNodeId={filterNode}
          onSelectNode={setFilterNode}
        />
      )}

      {run && selectedRawNodeId && (
        <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.5rem", alignItems: "center" }}>
          <div style={{ fontSize: "0.84rem" }}>
            已选中节点 <strong>#{selectedRawNodeId}</strong>{" "}
            <span className="zf-badge">{selectedNodeStatus || "pending"}</span>
          </div>
          <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
            <input
              className="zf-input"
              style={{ width: 200 }}
              value={inlineFeedback}
              onChange={(e) => setInlineFeedback(e.target.value)}
              placeholder="可选重试说明 / 放行理由"
            />
            {selectedNodeStatus === "failed" && (
              <button className="zf-btn" onClick={() => handleNodeAction("pass")}>{dict.passNode}</button>
            )}
            <button className="zf-btn" onClick={() => handleNodeAction("retry")}>{dict.retryNode}</button>
            <button className="zf-btn zf-btn-primary" onClick={() => handleNodeAction("rerun_from")}>{dict.rerunFromNode}</button>
            <button className="zf-btn" onClick={() => setFilterNode(null)}>清除选中</button>
          </div>
        </div>
      )}

      <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "0.5rem", alignItems: "center" }}>
          <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
            <button className={`zf-btn ${activeTab === "events" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("events")}>
              实时 SSE 事件流 ({filteredEvents.length})
            </button>
            <button className={`zf-btn ${activeTab === "workspace" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("workspace")}>
              {dict.workspaceTab}
            </button>
            <button className={`zf-btn ${activeTab === "artifacts" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("artifacts")}>
              交付产物 ({artifacts.length})
            </button>
            <button className={`zf-btn ${activeTab === "preview" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("preview")}>
              静态站点预览 {previewInfo ? `(${previewInfo.status})` : ""}
            </button>
            <button className={`zf-btn ${activeTab === "eval" ? "zf-btn-primary" : ""}`} onClick={() => setActiveTab("eval")}>
              AI 质量评估 {runEval ? `(${runEval.grade} · ${runEval.overall_score})` : ""}
            </button>
          </div>

          {activeTab === "events" && (
            <div style={{ display: "flex", gap: "0.35rem", alignItems: "center", flexWrap: "wrap" }}>
              {["all", "lifecycle", "model", "tool", "usage", "control", "log"].map((cat) => (
                <button
                  key={cat}
                  className={`zf-btn ${categoryFilter === cat ? "zf-btn-primary" : ""}`}
                  style={{ padding: "0.25rem 0.6rem", fontSize: "0.76rem" }}
                  onClick={() => setCategoryFilter(cat)}
                >
                  {cat}
                </button>
              ))}
            </div>
          )}
        </div>

        {activeTab === "events" && (
          <div style={{ maxHeight: 360, overflowY: "auto", display: "grid", gap: "0.4rem" }}>
            {filteredEvents.map((ev) => (
              <div
                key={ev.seq}
                style={{
                  padding: "0.45rem 0.65rem",
                  background: "var(--bg-canvas)",
                  border: "1px solid var(--border-subtle)",
                  borderRadius: "var(--radius-sm)",
                  fontFamily: "ui-monospace, SFMono-Regular, monospace",
                  fontSize: "0.78rem",
                }}
              >
                <span style={{ color: "var(--accent-amber)" }}>#{ev.seq} [{ev.category}]</span>{" "}
                <strong>{ev.event_type}</strong>
                {ev.node_id ? ` (${ev.node_id})` : ""} —{" "}
                <span style={{ color: "var(--text-muted)" }}>{JSON.stringify(ev.payload)}</span>
              </div>
            ))}
          </div>
        )}

        {activeTab === "workspace" && run && <WorkspacePane kind="run" targetId={run.id} />}

        {activeTab === "artifacts" && (
          <div style={{ display: "grid", gap: "0.65rem" }}>
            {artifacts.map((art) => (
              <div
                key={art.id}
                style={{
                  padding: "0.65rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  opacity: art.is_stale ? 0.65 : 1,
                }}
              >
                <div>
                  <div style={{ fontWeight: 600 }}>
                    {art.name} · {art.relative_path}
                    {art.is_stale && (
                      <span className="zf-badge" style={{ marginLeft: 8, color: "var(--status-warning)" }}>
                        {dict.staleArtifact}
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>
                    节点 {art.node_id} · attempt #{art.attempt} · {art.size_bytes} bytes · {art.media_type}
                  </div>
                </div>
                <div style={{ display: "flex", gap: "0.45rem" }}>
                  <button
                    className="zf-btn"
                    onClick={() => setPreviewArtifactId((p) => (p === art.id ? null : art.id))}
                  >
                    {previewArtifactId === art.id ? "收起预览" : "在线预览"}
                  </button>
                  <a className="zf-btn zf-btn-primary" href={flowApi.artifactDownloadUrl(art.id)} target="_blank" rel="noreferrer">
                    下载
                  </a>
                </div>
              </div>
            ))}
            {previewArtifactId && (
              <iframe
                title="Artifact Preview"
                src={flowApi.artifactPreviewUrl(previewArtifactId)}
                style={{
                  width: "100%",
                  height: 360,
                  border: "1px solid var(--border-strong)",
                  borderRadius: "var(--radius-md)",
                  background: "#ffffff",
                }}
              />
            )}
          </div>
        )}

        {activeTab === "preview" && run && (
          <div style={{ display: "grid", gap: "0.65rem" }}>
            {previewInfo ? (
              <>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: "0.84rem" }}>
                    目录 `{previewInfo.source_path}` · {previewInfo.file_count} 文件 · {previewInfo.total_bytes} 字节
                  </span>
                  <div style={{ display: "flex", gap: "0.4rem" }}>
                    <a className="zf-btn" href={previewInfo.preview_url} target="_blank" rel="noreferrer">新窗口打开</a>
                    <button className="zf-btn" onClick={() => void flowExtApi.stopRunPreview(run.id).then(() => loadDetail(run.id))}>停止托管</button>
                  </div>
                </div>
                <iframe
                  title="Static Site Preview"
                  src={previewInfo.preview_url}
                  style={{ width: "100%", height: 420, border: "1px solid var(--border-strong)", borderRadius: 8, background: "#ffffff" }}
                />
              </>
            ) : (
              <div style={{ color: "var(--text-muted)", fontSize: "0.86rem" }}>
                当前 Run 未声明 `metadata.preview.enabled = true` 或尚未归档前端静态构建目录。
              </div>
            )}
          </div>
        )}

        {activeTab === "eval" && run && (
          <div style={{ display: "grid", gap: "0.75rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <div>
                <strong>综合评分：{runEval ? `${runEval.overall_score} (${runEval.grade})` : "未评估"}</strong>
                {runEval && <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{runEval.summary}</div>}
              </div>
              <button className="zf-btn zf-btn-primary" onClick={() => void flowExtApi.evaluateRunNow(run.id).then(setRunEval)}>
                立即重新评估
              </button>
            </div>
            {runEval && (
              <>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: "0.6rem" }}>
                  {Object.values(runEval.dimensions_json || {}).map((dim) => (
                    <div key={dim.key} style={{ padding: "0.6rem", background: "var(--bg-canvas)", borderRadius: 8, border: "1px solid var(--border-subtle)" }}>
                      <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.82rem" }}>
                        <strong>{dim.label}</strong>
                        <span style={{ color: "var(--accent-amber)" }}>{dim.score.toFixed(0)}</span>
                      </div>
                      <div style={{ height: 5, background: "var(--bg-subtle)", borderRadius: 4, margin: "0.35rem 0" }}>
                        <div style={{ width: `${Math.min(100, dim.score)}%`, height: "100%", background: "var(--accent-amber)", borderRadius: 4 }} />
                      </div>
                      <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>{dim.findings?.join("；") || "-"}</div>
                    </div>
                  ))}
                </div>
                {(runEval.recommendations_json || []).map((rec) => {
                  const applied = rec.applied || (runEval.applied_recommendations_json || []).includes(rec.id);
                  return (
                    <div key={rec.id} style={{ padding: "0.65rem", border: "1px solid var(--border-subtle)", borderRadius: 8, display: "flex", justifyContent: "space-between", alignItems: "center", gap: "0.5rem" }}>
                      <div>
                        <strong style={{ fontSize: "0.85rem" }}>{rec.title}</strong>
                        <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>{rec.rationale}</div>
                      </div>
                      <button
                        className="zf-btn zf-btn-primary"
                        disabled={applied}
                        onClick={() => void flowExtApi.applyEvalRec(run.id, rec.id).then(setRunEval)}
                      >
                        {applied ? "已采纳沉淀" : "一键采纳"}
                      </button>
                    </div>
                  );
                })}
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
