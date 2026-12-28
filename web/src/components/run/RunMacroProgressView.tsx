import { useRef } from "react";
import type { I18nDict } from "../../i18n/translations";
import type { ArtifactRecord, NodeRunRecord, WorkflowIr } from "../../types/flow";
import type { MacroNodeProgress, RunManagerOverview, RunProgressOverview } from "../../types/flowExt";
import type { ReviewCommentItem } from "../../utils/reviewComments";
import { ErrorActionHint } from "../ui/ErrorActionHint";
import { NodeDetailDrawer } from "./NodeDetailDrawer";
import { SopSwimlaneCard } from "./SopSwimlaneCard";

interface Props {
  dict: I18nDict;
  progress: RunProgressOverview | null;
  selectedNodeId: string | null;
  workflowIr?: WorkflowIr;
  nodeRuns?: NodeRunRecord[];
  runName?: string;
  runStartedAt?: string | null;
  runFinishedAt?: string | null;
  managerOverview?: RunManagerOverview | null;
  reviewComments?: ReviewCommentItem[];
  onClearReviewComments?: () => void;
  onSelectNode: (nodeId: string | null) => void;
  onOpenSandbox?: (sandboxId: string) => void;
  onNavigateTab?: (tab: string) => void;
  onOpenLogs?: () => void;
  onInspectArtifact?: (artifact: ArtifactRecord) => void;
}

const NODE_COLOR: Record<string, string> = {
  succeeded: "var(--status-success)",
  running: "var(--status-running)",
  failed: "var(--status-danger)",
  waiting_approval: "var(--status-warning)",
  waiting_input: "var(--status-warning)",
  paused: "var(--accent-amber)",
  skipped: "var(--status-muted)",
  reworked: "var(--accent-amber)",
  pending: "var(--border-strong)",
};

function fmtMs(ms?: number | null): string {
  if (ms === null || ms === undefined) return "-";
  if (ms < 1000) return `${ms}ms`;
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${s % 60}s`;
}

export function RunMacroProgressView({
  dict,
  progress,
  selectedNodeId,
  workflowIr,
  nodeRuns,
  runName,
  runStartedAt,
  runFinishedAt,
  managerOverview,
  reviewComments,
  onClearReviewComments,
  onSelectNode,
  onOpenSandbox,
  onNavigateTab,
  onOpenLogs,
  onInspectArtifact,
}: Props) {
  const nodeListRef = useRef<HTMLDivElement | null>(null);

  if (!progress) {
    return (
      <div className="zf-card" style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
        {dict.macroProgressEmpty}
      </div>
    );
  }

  const allNodes: MacroNodeProgress[] = [...progress.nodes, ...progress.finally_nodes];
  const selectedNode = selectedNodeId
    ? allNodes.find((n) => n.node_id === selectedNodeId) ?? null
    : null;
  const modelSlices = Object.entries(progress.usage_by_model ?? {});
  const showSwimlane = Boolean(workflowIr && nodeRuns);

  const renderCard = (n: MacroNodeProgress) => {
    const color = NODE_COLOR[n.status] ?? "var(--status-muted)";
    const active = selectedNodeId === n.node_id;
    const totalTok = (n.usage?.input_tokens ?? 0) + (n.usage?.output_tokens ?? 0);
    return (
      <div
        key={`${n.is_finally ? "fin" : "n"}-${n.node_id}`}
        onClick={() => onSelectNode(active ? null : n.node_id)}
        style={{
          cursor: "pointer",
          padding: "0.7rem 0.8rem",
          borderRadius: "var(--radius-md)",
          border: active ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
          borderLeft: `4px solid ${color}`,
          background: active ? "var(--accent-amber-soft)" : "var(--bg-subtle)",
          display: "grid",
          gap: "0.38rem",
          opacity: n.enabled ? 1 : 0.6,
        }}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <strong style={{ fontSize: "0.88rem" }}>{n.title}</strong>
            <span className="zf-badge" style={{ fontFamily: "var(--font-mono)", fontSize: "0.69rem" }}>{n.node_id}</span>
            <span className="zf-badge" style={{ fontSize: "0.69rem" }}>{n.kind}</span>
            {n.is_finally && <span className="zf-badge" style={{ fontSize: "0.69rem" }}>finally</span>}
            {n.subtitle && <span style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>{n.subtitle}</span>}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
            <span className="zf-badge" style={{ color, borderColor: color, fontWeight: 600 }}>{n.status}</span>
            {n.attempt_count > 1 && <span className="zf-badge">#{n.latest_attempt}</span>}
            {n.rework_count > 0 && <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>rework {n.rework_count}</span>}
            <span style={{ fontSize: "0.75rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
              {fmtMs(n.duration_ms)}
            </span>
          </div>
        </div>

        {/* 活动摘要 / 错误 / 门禁 */}
        {(n.current_activity || n.latest_error) && (
          <div style={{ fontSize: "0.76rem", color: n.latest_error ? "var(--status-danger)" : "var(--text-primary)" }}>
            {n.latest_error ? (
              <div onClick={(e) => e.stopPropagation()}>
                {n.failure_reason && <span className="zf-badge" style={{ marginRight: 6, color: "var(--status-danger)", borderColor: "var(--status-danger)" }}>{n.failure_reason}</span>}
                {n.latest_error}
                <ErrorActionHint
                  dict={dict}
                  errorText={n.latest_error}
                  failureReason={n.failure_reason}
                  onNavigateTab={onNavigateTab}
                />
              </div>
            ) : (
              n.current_activity
            )}
          </div>
        )}

        {/* 统计微标 */}
        <div style={{ display: "flex", gap: "0.75rem", flexWrap: "wrap", fontSize: "0.72rem", color: "var(--text-muted)" }}>
          <span>事件 {n.event_count}</span>
          <span>工具 {n.tool_call_count}</span>
          <span>产物 {n.artifact_count}</span>
          {n.steers_count > 0 && <span style={{ color: "var(--accent-amber)" }}>引导 {n.steers_count}</span>}
          {totalTok > 0 && <span>Tokens {totalTok.toLocaleString()}</span>}
          {(n.usage?.cost_usd ?? 0) > 0 && <span>${n.usage.cost_usd.toFixed(4)}</span>}
          {n.gate_summary && (
            <span style={{ color: n.gate_summary.failed > 0 ? "var(--status-danger)" : "var(--status-success)" }}>
              Gate {n.gate_summary.decision ?? "-"} ({n.gate_summary.failed > 0 ? `${n.gate_summary.failed} findings` : "ok"})
            </span>
          )}
          {n.child_run && (
            <span className="zf-badge">SubFlow: {n.child_run.status}</span>
          )}
        </div>

        {/* 阶段耗时微条 */}
        {n.phase_timings && n.phase_timings.length > 0 && (
          <div style={{ display: "flex", height: 4, borderRadius: 4, overflow: "hidden", background: "var(--bg-canvas)" }}>
            {n.phase_timings.map((p, idx) => {
              const colors = ["var(--text-primary)", "var(--text-secondary)", "var(--text-muted)", "var(--border-strong)", "var(--bg-hover)"];
              const sum = Math.max(1, n.phase_timings.reduce((acc, x) => acc + Math.max(1, x.phase_elapsed_ms), 0));
              return (
                <div
                  key={`${p.phase}-${idx}`}
                  title={`${p.phase}: +${p.phase_elapsed_ms}ms`}
                  style={{ width: `${Math.max(5, (Math.max(1, p.phase_elapsed_ms) / sum) * 100)}%`, background: colors[idx % colors.length] }}
                />
              );
            })}
          </div>
        )}
      </div>
    );
  };

  const hasAuxSummary =
    progress.running_nodes > 0 ||
    progress.waiting_nodes > 0 ||
    progress.failed_nodes > 0 ||
    Boolean(progress.sandbox_summary) ||
    modelSlices.length > 0;

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      {/* 顶部总览：具备 IR 与运行切片时升级为双态泳道卡片，否则保留经典进度条 */}
      {showSwimlane && workflowIr && nodeRuns ? (
        <>
          <SopSwimlaneCard
            dict={dict}
            title={runName || workflowIr.name || dict.macroProgressTitle}
            status={progress.status}
            ir={workflowIr}
            nodeRuns={nodeRuns}
            progress={progress}
            managerOverview={managerOverview}
            startedAt={runStartedAt}
            finishedAt={runFinishedAt}
            selectedNodeId={selectedNodeId}
            onSelectNode={(nid) => onSelectNode(selectedNodeId === nid ? null : nid)}
            onOpenLogs={onOpenLogs}
            onScrollToDetails={() => nodeListRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" })}
          />
          {hasAuxSummary && (
            <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", padding: "0.6rem 0.9rem" }}>
              <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center", fontSize: "0.72rem", color: "var(--text-muted)" }}>
                {progress.running_nodes > 0 && (
                  <span className="zf-badge" style={{ color: "var(--status-running)" }}>
                    {dict.macroActiveNodes} {progress.running_nodes}
                  </span>
                )}
                {progress.waiting_nodes > 0 && (
                  <span className="zf-badge" style={{ color: "var(--status-warning)" }}>
                    waiting {progress.waiting_nodes}
                  </span>
                )}
                {progress.failed_nodes > 0 && (
                  <span className="zf-badge" style={{ color: "var(--status-danger)" }}>
                    failed {progress.failed_nodes}
                  </span>
                )}
                {modelSlices.length > 0 && <span>{dict.macroTokenBreakdown}:</span>}
                {modelSlices.map(([key, u]) => (
                  <span key={key} className="zf-badge" style={{ fontSize: "0.69rem" }}>
                    {key}: {(u.input_tokens + u.output_tokens).toLocaleString()} tok
                    {u.cost_usd > 0 ? ` · $${u.cost_usd.toFixed(4)}` : ""}
                  </span>
                ))}
              </div>
              {progress.sandbox_summary && (
                <button
                  className="zf-btn"
                  style={{ padding: "0.22rem 0.55rem", fontSize: "0.75rem" }}
                  onClick={() => onOpenSandbox?.(progress.sandbox_summary!.id)}
                >
                  沙箱: {progress.sandbox_summary.name} ({progress.sandbox_summary.driver} · {progress.sandbox_summary.status})
                </button>
              )}
            </div>
          )}
        </>
      ) : (
        <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <strong style={{ fontSize: "0.95rem" }}>{dict.macroProgressTitle}</strong>
              <span className="zf-badge" style={{ color: "var(--accent-amber)", borderColor: "var(--accent-amber)" }}>
                {progress.completed_nodes} / {progress.total_nodes} ({progress.progress_pct}%)
              </span>
              <span style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
                {dict.macroElapsed}: {fmtMs(progress.elapsed_ms)}
              </span>
              {progress.running_nodes > 0 && (
                <span className="zf-badge" style={{ color: "var(--status-running)" }}>
                  {dict.macroActiveNodes} {progress.running_nodes}
                </span>
              )}
              {progress.waiting_nodes > 0 && (
                <span className="zf-badge" style={{ color: "var(--status-warning)" }}>
                  waiting {progress.waiting_nodes}
                </span>
              )}
              {progress.failed_nodes > 0 && (
                <span className="zf-badge" style={{ color: "var(--status-danger)" }}>
                  failed {progress.failed_nodes}
                </span>
              )}
            </div>
            {progress.sandbox_summary && (
              <button
                className="zf-btn"
                style={{ padding: "0.22rem 0.55rem", fontSize: "0.75rem" }}
                onClick={() => onOpenSandbox?.(progress.sandbox_summary!.id)}
              >
                沙箱: {progress.sandbox_summary.name} ({progress.sandbox_summary.driver} · {progress.sandbox_summary.status})
              </button>
            )}
          </div>

          <div style={{ height: 8, borderRadius: 6, background: "var(--bg-canvas)", overflow: "hidden" }}>
            <div
              style={{
                height: "100%",
                width: `${progress.progress_pct}%`,
                background: progress.failed_nodes > 0 ? "var(--status-danger)" : "var(--status-success)",
                transition: "width 0.25s ease",
              }}
            />
          </div>

          {modelSlices.length > 0 && (
            <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center", fontSize: "0.72rem", color: "var(--text-muted)" }}>
              <span>{dict.macroTokenBreakdown}:</span>
              {modelSlices.map(([key, u]) => (
                <span key={key} className="zf-badge" style={{ fontSize: "0.69rem" }}>
                  {key}: {(u.input_tokens + u.output_tokens).toLocaleString()} tok
                  {u.cost_usd > 0 ? ` · $${u.cost_usd.toFixed(4)}` : ""}
                </span>
              ))}
            </div>
          )}
        </div>
      )}

      {/* 主节点列表 + 点击下钻抽屉 */}
      <div ref={nodeListRef} style={{ display: "grid", gap: "0.5rem" }}>
        {progress.nodes.map(renderCard)}
        {progress.finally_nodes.length > 0 && (
          <>
            <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", marginTop: 4 }}>finally_nodes</div>
            {progress.finally_nodes.map(renderCard)}
          </>
        )}
      </div>

      {selectedNode && (
        <NodeDetailDrawer
          dict={dict}
          runId={progress.run_id}
          node={selectedNode}
          reviewComments={reviewComments}
          onClearReviewComments={onClearReviewComments}
          onClose={() => onSelectNode(null)}
          onOpenSandbox={onOpenSandbox}
          onNavigateTab={onNavigateTab}
          onInspectArtifact={onInspectArtifact}
        />
      )}
    </div>
  );
}
