import { useEffect, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type { ArtifactRecord } from "../../types/flow";
import type { MacroNodeProgress, NodeDetailResponse } from "../../types/flowExt";
import { ErrorActionHint } from "../ui/ErrorActionHint";
import { useUiFeedback } from "../ui/ToastProvider";
import { composeFeedbackWithReview, type ReviewCommentItem } from "../../utils/reviewComments";
import { AgentTraceTimeline } from "./AgentTraceTimeline";

interface Props {
  dict: I18nDict;
  runId: string;
  node: MacroNodeProgress;
  reviewComments?: ReviewCommentItem[];
  onClearReviewComments?: () => void;
  onClose: () => void;
  onOpenSandbox?: (sandboxId: string) => void;
  onNavigateTab?: (tab: string) => void;
  onInspectArtifact?: (artifact: ArtifactRecord) => void;
}

export function NodeDetailDrawer({
  dict,
  runId,
  node,
  reviewComments = [],
  onClearReviewComments,
  onClose,
  onOpenSandbox,
  onNavigateTab,
  onInspectArtifact,
}: Props) {
  const ui = useUiFeedback();
  const [detail, setDetail] = useState<NodeDetailResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [selectedAttempt, setSelectedAttempt] = useState<number | undefined>(undefined);
  const [subTab, setSubTab] = useState<"trace" | "receipt" | "gate" | "artifacts">("trace");
  const [steerText, setSteerText] = useState("");
  const [attachReview, setAttachReview] = useState(true);
  const [sendingSteer, setSendingSteer] = useState(false);

  async function load(att?: number) {
    setLoading(true);
    try {
      const res = await flowExtApi.getNodeDetail(runId, node.node_id, att, 400);
      setDetail(res);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    setSelectedAttempt(undefined);
    void load(undefined);
  }, [runId, node.node_id, node.latest_attempt]);

  const attempts = detail?.attempts ?? [];
  const activeAttemptRecord =
    (selectedAttempt !== undefined
      ? attempts.find((a) => a.attempt === selectedAttempt)
      : attempts[attempts.length - 1]) ?? null;

  async function sendSteer() {
    const merged =
      attachReview && reviewComments.length > 0
        ? composeFeedbackWithReview(steerText, reviewComments)
        : steerText.trim();
    if (!merged) return;
    setSendingSteer(true);
    try {
      await flowExtApi.steerRunNode(runId, node.node_id, merged, selectedAttempt);
      setSteerText("");
      if (attachReview && reviewComments.length > 0) {
        onClearReviewComments?.();
      }
      ui.success("已提交运行中引导指令");
      await load(selectedAttempt);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSendingSteer(false);
    }
  }

  const phases = activeAttemptRecord?.phase_timings ?? node.phase_timings ?? [];
  const totalPhaseMs = Math.max(1, phases.reduce((acc, p) => acc + Math.max(1, p.phase_elapsed_ms), 0));

  return (
    <div
      className="zf-card"
      style={{
        display: "grid",
        gap: "0.75rem",
        borderColor: "var(--accent-amber)",
        background: "var(--bg-surface)",
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 8, flexWrap: "wrap" }}>
        <div style={{ display: "grid", gap: 4 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <strong style={{ fontSize: "0.98rem" }}>{node.title}</strong>
            <span className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>#{node.node_id}</span>
            <span className="zf-badge">{node.kind}</span>
            <span className="zf-badge">{node.status}</span>
            {node.failure_reason && (
              <span className="zf-badge" style={{ color: "var(--status-danger)", borderColor: "var(--status-danger)" }}>
                {node.failure_reason}
              </span>
            )}
          </div>
          <div style={{ display: "flex", gap: "0.7rem", fontSize: "0.76rem", color: "var(--text-muted)", flexWrap: "wrap" }}>
            {node.current_activity && <span>当前活动: {node.current_activity}</span>}
            {node.container_name && (
              <button
                className="zf-btn"
                style={{ padding: "0.08rem 0.4rem", fontSize: "0.72rem" }}
                onClick={() => node.sandbox_id && onOpenSandbox?.(node.sandbox_id)}
              >
                容器: {node.container_name}
              </button>
            )}
          </div>
        </div>
        <button className="zf-btn" onClick={onClose}>{dict.close}</button>
      </div>

      {/* 尝试轮次切换 */}
      {attempts.length > 0 && (
        <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap", alignItems: "center" }}>
          <span style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>轮次:</span>
          <button
            className={`zf-btn ${selectedAttempt === undefined ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }}
            onClick={() => {
              setSelectedAttempt(undefined);
              void load(undefined);
            }}
          >
            全部 ({attempts.length})
          </button>
          {attempts.map((a) => (
            <button
              key={a.id}
              className={`zf-btn ${selectedAttempt === a.attempt ? "zf-btn-primary" : ""}`}
              style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }}
              onClick={() => {
                setSelectedAttempt(a.attempt);
                void load(a.attempt);
              }}
            >
              Attempt #{a.attempt} ({a.status})
            </button>
          ))}
        </div>
      )}

      {/* 阶段耗时瀑布条 */}
      {phases.length > 0 && (
        <div style={{ display: "grid", gap: 4 }}>
          <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>阶段耗时瀑布</div>
          <div style={{ display: "flex", height: 10, borderRadius: 6, overflow: "hidden", background: "var(--bg-canvas)" }}>
            {phases.map((p, idx) => {
              const palette = ["var(--text-primary)", "var(--text-secondary)", "var(--text-muted)", "var(--border-strong)", "var(--bg-hover)"];
              const pct = Math.max(4, (Math.max(1, p.phase_elapsed_ms) / totalPhaseMs) * 100);
              return (
                <div
                  key={`${p.phase}-${idx}`}
                  title={`${p.phase}: +${p.phase_elapsed_ms}ms (累计 ${p.total_elapsed_ms}ms)`}
                  style={{ width: `${pct}%`, background: palette[idx % palette.length] }}
                />
              );
            })}
          </div>
          <div style={{ display: "flex", gap: "0.6rem", flexWrap: "wrap", fontSize: "0.7rem", color: "var(--text-muted)" }}>
            {phases.map((p, idx) => (
              <span key={`${p.phase}-l-${idx}`}>
                <strong>{p.phase}</strong> +{p.phase_elapsed_ms}ms
              </span>
            ))}
          </div>
        </div>
      )}

      {/* 子视图切换 */}
      <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
        <button className={`zf-btn ${subTab === "trace" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("trace")}>
          {dict.nodeTraceTab} ({detail?.trace.length ?? 0})
        </button>
        <button className={`zf-btn ${subTab === "gate" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("gate")}>
          {dict.nodeGateOutputsTab}
        </button>
        <button className={`zf-btn ${subTab === "receipt" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("receipt")}>
          {dict.nodeReceiptTab}
        </button>
        <button className={`zf-btn ${subTab === "artifacts" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("artifacts")}>
          {dict.nodeArtifactsTab} ({detail?.artifacts.length ?? 0})
        </button>
      </div>

      {loading && !detail ? (
        <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>{dict.loading}</div>
      ) : subTab === "trace" ? (
        <AgentTraceTimeline dict={dict} items={detail?.trace ?? []} />
      ) : subTab === "gate" ? (
        <div style={{ display: "grid", gap: "0.65rem" }}>
          {activeAttemptRecord?.gate_result && (
            <div style={{ display: "grid", gap: 6 }}>
              <div style={{ fontWeight: 600, fontSize: "0.82rem" }}>
                Gate Decision: {activeAttemptRecord.gate_result.decision ?? "-"} — {activeAttemptRecord.gate_result.reason}
              </div>
              {Array.isArray(activeAttemptRecord.gate_result.findings) &&
                activeAttemptRecord.gate_result.findings.length > 0 && (
                  <div style={{ display: "grid", gap: 4 }}>
                    {activeAttemptRecord.gate_result.findings.map((f, i) => (
                      <div key={i} style={{ padding: "0.35rem 0.5rem", borderRadius: 6, background: "var(--status-danger-soft)", color: "var(--status-danger)", fontSize: "0.78rem" }}>
                        <strong>[{f.severity ?? "error"}{f.code ? `:${f.code}` : ""}]</strong>{" "}
                        {f.title || f.message || "-"}
                        {f.evidence ? <div style={{ color: "var(--text-muted)", marginTop: 2, fontSize: "0.73rem" }}>{f.evidence}</div> : null}
                        {f.file ? ` (${f.file}${f.line ? `:${f.line}` : ""})` : ""}
                      </div>
                    ))}
                  </div>
                )}
            </div>
          )}
          <div>
            <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", marginBottom: 4 }}>节点 Outputs</div>
            <pre style={{ margin: 0, fontSize: "0.74rem", fontFamily: "var(--font-mono)", background: "var(--bg-canvas)", padding: "0.55rem", borderRadius: "var(--radius-sm)", overflowX: "auto", maxHeight: 280 }}>
              {JSON.stringify(activeAttemptRecord?.outputs ?? {}, null, 2)}
            </pre>
          </div>
          {activeAttemptRecord?.error && (
            <div style={{ fontSize: "0.78rem", color: "var(--status-danger)", background: "var(--status-danger-soft)", padding: "0.45rem 0.6rem", borderRadius: "var(--radius-sm)" }}>
              <div>{activeAttemptRecord.error}</div>
              <ErrorActionHint
                dict={dict}
                errorText={activeAttemptRecord.error}
                failureReason={node.failure_reason}
                onNavigateTab={onNavigateTab}
              />
            </div>
          )}
        </div>
      ) : subTab === "receipt" ? (
        detail?.context_receipt ? (
          <div style={{ display: "grid", gap: "0.5rem" }}>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", fontSize: "0.74rem" }}>
              {detail.context_receipt.harness && <span className="zf-badge">Harness: {detail.context_receipt.harness}</span>}
              {detail.context_receipt.model && <span className="zf-badge">Model: {detail.context_receipt.model}</span>}
              {detail.context_receipt.role_ref && <span className="zf-badge">Role: {detail.context_receipt.role_ref}</span>}
              {detail.context_receipt.sandbox_driver && (
                <span className="zf-badge">
                  Sandbox: {detail.context_receipt.sandbox_driver}
                  {detail.context_receipt.network_mode ? ` (${detail.context_receipt.network_mode})` : ""}
                </span>
              )}
              {(detail.context_receipt.rule_keys?.length ?? 0) > 0 && (
                <span className="zf-badge">Rules: {detail.context_receipt.rule_keys!.join(", ")}</span>
              )}
              {(detail.context_receipt.skill_keys?.length ?? 0) > 0 && (
                <span className="zf-badge">Skills: {detail.context_receipt.skill_keys!.join(", ")}</span>
              )}
              {(detail.context_receipt.mcp_keys?.length ?? 0) > 0 && (
                <span className="zf-badge">MCP: {detail.context_receipt.mcp_keys!.join(", ")}</span>
              )}
              {(detail.context_receipt.injected_secret_names?.length ?? 0) > 0 && (
                <span className="zf-badge">Secrets: {detail.context_receipt.injected_secret_names!.join(", ")}</span>
              )}
            </div>
            <pre style={{ margin: 0, fontSize: "0.74rem", fontFamily: "var(--font-mono)", background: "var(--bg-canvas)", padding: "0.55rem", borderRadius: "var(--radius-sm)", overflowX: "auto", maxHeight: 300 }}>
              {JSON.stringify(detail.context_receipt, null, 2)}
            </pre>
          </div>
        ) : (
          <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>该节点尚无上下文注入回执记录。</div>
        )
      ) : (
        <div style={{ display: "grid", gap: "0.4rem" }}>
          {(detail?.artifacts ?? []).length === 0 ? (
            <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>暂无产物。</div>
          ) : (
            (detail?.artifacts ?? []).map((a) => (
              <div
                key={a.id}
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  padding: "0.45rem 0.6rem",
                  border: "1px solid var(--border-subtle)",
                  borderRadius: "var(--radius-sm)",
                  fontSize: "0.78rem",
                }}
              >
                <div>
                  <strong>{a.name}</strong> <span style={{ color: "var(--text-muted)" }}>{a.relative_path}</span>{" "}
                  {a.is_stale && <span className="zf-badge" style={{ color: "var(--status-warning)" }}>{dict.staleArtifact}</span>}
                </div>
                <button className="zf-btn" style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }} onClick={() => onInspectArtifact?.(a)}>
                  预览
                </button>
              </div>
            ))
          )}
        </div>
      )}

      {/* 运行中补充引导（Steering） */}
      <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: "0.6rem", display: "grid", gap: "0.4rem" }}>
        {reviewComments.length > 0 && (
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              padding: "0.35rem 0.55rem",
              borderRadius: 6,
              background: "var(--bg-subtle)",
              border: "1px solid var(--accent-amber)",
              fontSize: "0.74rem",
              gap: 8,
            }}
          >
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input
                type="checkbox"
                checked={attachReview}
                onChange={(e) => setAttachReview(e.target.checked)}
              />
              已附带 <strong>{reviewComments.length}</strong> 条 Diff 行级批注
            </label>
            {onClearReviewComments && (
              <button
                type="button"
                className="zf-btn"
                style={{ fontSize: "0.68rem", padding: "0.08rem 0.4rem" }}
                onClick={onClearReviewComments}
              >
                清空批注
              </button>
            )}
          </div>
        )}
        <div style={{ display: "flex", gap: "0.45rem" }}>
          <input
            className="zf-input"
            placeholder={dict.nodeSteerPlaceholder}
            value={steerText}
            onChange={(e) => setSteerText(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && !e.shiftKey && void sendSteer()}
          />
          <button
            className="zf-btn zf-btn-primary"
            disabled={sendingSteer || (!steerText.trim() && !(attachReview && reviewComments.length > 0))}
            onClick={() => void sendSteer()}
          >
            {dict.nodeSteerSend}
          </button>
        </div>
        {(detail?.steers ?? []).length > 0 && (
          <div style={{ display: "grid", gap: 3, fontSize: "0.74rem", color: "var(--text-muted)" }}>
            {(detail?.steers ?? []).map((s) => (
              <div key={s.id}>
                <span className="zf-badge" style={{ marginRight: 6 }}>{s.status}</span>
                {s.content}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
