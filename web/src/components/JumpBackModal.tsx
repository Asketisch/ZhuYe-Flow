import { useEffect, useMemo, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type {
  JumpTargetCandidate,
  PauseMode,
  RunRecord,
  WorkspaceJumpPolicy,
} from "../types/flow";
import { IconRefresh, IconX } from "./ui/Icons";
import { composeFeedbackWithReview, type ReviewCommentItem } from "../utils/reviewComments";

interface Props {
  run: RunRecord;
  fromNodeId: string | null;
  reviewComments?: ReviewCommentItem[];
  onClearReviewComments?: () => void;
  onClose: () => void;
  onJumped: (deferred: boolean) => Promise<void> | void;
  onError: (msg: string) => void;
}

/** 跳转到任意拓扑前置节点弹窗：预览将重置的下游子图与 Stale 产物，并支持 Keep / RollbackGit */
export function JumpBackModal({
  run,
  fromNodeId,
  reviewComments = [],
  onClearReviewComments,
  onClose,
  onJumped,
  onError,
}: Props) {
  const anchorNode = fromNodeId || run.workflow_snapshot.workflow.nodes[0]?.id || "";
  const [candidates, setCandidates] = useState<JumpTargetCandidate[]>([]);
  const [loading, setLoading] = useState(true);
  const [targetId, setTargetId] = useState("");
  const [reason, setReason] = useState("人工触发前置节点回跳");
  const [feedback, setFeedback] = useState("");
  const [attachReview, setAttachReview] = useState(true);
  const [varsJson, setVarsJson] = useState("{}");
  const [workspacePolicy, setWorkspacePolicy] = useState<WorkspaceJumpPolicy>("keep");
  const [pauseMode, setPauseMode] = useState<PauseMode>("after_current");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      if (!anchorNode) {
        setLoading(false);
        return;
      }
      setLoading(true);
      try {
        const res = await flowExtApi.listJumpTargets(run.id, anchorNode);
        if (cancelled) return;
        setCandidates(res.items);
        if (res.items.length > 0) {
          const preferred = res.items.find((c) => !c.is_self) || res.items[0];
          setTargetId(preferred.node_id);
        }
      } catch (e) {
        if (!cancelled) onError(e instanceof Error ? e.message : String(e));
      } finally {
        if (!cancelled) setLoading(false);
      }
    }
    void load();
    return () => {
      cancelled = true;
    };
  }, [run.id, anchorNode]);

  const selected = useMemo(
    () => candidates.find((c) => c.node_id === targetId) || null,
    [candidates, targetId],
  );
  const isRunning = run.status === "running" || run.status === "queued";

  async function submit() {
    if (!targetId) {
      onError("请选择目标前置节点");
      return;
    }
    let varsPatch: Record<string, unknown> = {};
    const trimmed = varsJson.trim();
    if (trimmed && trimmed !== "{}") {
      try {
        const parsed = JSON.parse(trimmed);
        if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
          onError("变量补丁必须是 JSON 对象");
          return;
        }
        varsPatch = parsed as Record<string, unknown>;
      } catch {
        onError("变量补丁 JSON 格式无效");
        return;
      }
    }
    const mergedFeedback =
      attachReview && reviewComments.length > 0
        ? composeFeedbackWithReview(feedback, reviewComments)
        : feedback.trim();
    setSubmitting(true);
    try {
      const res = await flowExtApi.jumpToNode(run.id, {
        from_node_id: fromNodeId,
        target_node_id: targetId,
        reason: reason.trim() || "人工回跳前置节点",
        feedback: mergedFeedback || undefined,
        variables_patch: varsPatch,
        workspace_policy: workspacePolicy,
        pause_mode: pauseMode,
      });
      if (attachReview && reviewComments.length > 0) {
        onClearReviewComments?.();
      }
      await onJumped(res.deferred);
      onClose();
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="zf-modal-backdrop" onClick={onClose}>
      <div
        className="zf-card"
        style={{ width: "min(620px, 94vw)", maxHeight: "88vh", overflowY: "auto", display: "grid", gap: "0.75rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>
            跳转到前置节点 {fromNodeId ? `(起点 #${fromNodeId})` : ""}
          </strong>
          <button className="zf-btn" onClick={onClose}>
            <IconX size={13} />
          </button>
        </div>

        {loading ? (
          <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>正在计算拓扑前置节点与影响面…</div>
        ) : candidates.length === 0 ? (
          <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>当前节点没有可用的前置跳转目标。</div>
        ) : (
          <>
            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>目标节点（按拓扑距离排序）</span>
              <select
                className="zf-select"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              >
                {candidates.map((c) => (
                  <option key={c.node_id} value={c.node_id}>
                    {c.is_self
                      ? `#${c.node_id} · ${c.title} (当前节点原地重跑)`
                      : `#${c.node_id} · ${c.title} (-${c.distance} 步${c.status ? ` · ${c.status}` : ""})`}
                  </option>
                ))}
              </select>
            </label>

            {selected && (
              <div
                style={{
                  padding: "0.6rem 0.75rem",
                  borderRadius: 8,
                  background: "var(--bg-subtle)",
                  display: "grid",
                  gap: 4,
                  fontSize: "0.78rem",
                }}
              >
                <div>
                  <strong>将重置并重跑以下下游节点 ({selected.reset_nodes.length})：</strong>
                  <span style={{ fontFamily: "var(--font-mono)" }}>
                    {selected.reset_nodes.join(" → ")}
                  </span>
                </div>
                <div>
                  <strong>受影响产物：</strong>
                  {selected.stale_artifact_count} 个已产出 Artifact 将被标记为 stale（并行无关分支不受影响）
                </div>
                {selected.git_head_sha && (
                  <div>
                    <strong>目标节点执行前 Git 快照：</strong>
                    <code>{selected.git_head_sha.slice(0, 12)}</code>
                  </div>
                )}
              </div>
            )}

            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>工作区代码处理策略</span>
              <select
                className="zf-select"
                value={workspacePolicy}
                onChange={(e) => setWorkspacePolicy(e.target.value as WorkspaceJumpPolicy)}
              >
                <option value="keep">keep（保留当前工作区文件修改，推荐）</option>
                <option value="rollback_git" disabled={!selected?.git_head_sha}>
                  rollback_git（自动 git stash 后回退到节点执行前 commit）
                </option>
              </select>
            </label>

            {isRunning && (
              <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
                <span>Run 正在运行：中断时机</span>
                <select
                  className="zf-select"
                  value={pauseMode}
                  onChange={(e) => setPauseMode(e.target.value as PauseMode)}
                >
                  <option value="after_current">等待当前在途节点完成后立即跳转</option>
                  <option value="immediate">立即中断正在执行的节点并跳转</option>
                </select>
              </label>
            )}

            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>跳转原因</span>
              <input
                className="zf-input"
                value={reason}
                onChange={(e) => setReason(e.target.value)}
              />
            </label>

            {reviewComments.length > 0 && (
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  padding: "0.4rem 0.6rem",
                  borderRadius: 6,
                  background: "var(--bg-subtle)",
                  border: "1px solid var(--accent-amber)",
                  fontSize: "0.76rem",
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
                    style={{ fontSize: "0.7rem", padding: "0.1rem 0.45rem" }}
                    onClick={onClearReviewComments}
                  >
                    清空批注
                  </button>
                )}
              </div>
            )}

            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>补充人工指引 (写入 human_guidance，可供目标节点消费)</span>
              <textarea
                className="zf-textarea"
                rows={2}
                placeholder="例如：请补充单元测试并修复鉴权边界…"
                value={feedback}
                onChange={(e) => setFeedback(e.target.value)}
              />
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>附加变量补丁 (JSON，可选)</span>
              <textarea
                className="zf-textarea"
                rows={2}
                style={{ fontFamily: "var(--font-mono)", fontSize: "0.76rem" }}
                value={varsJson}
                onChange={(e) => setVarsJson(e.target.value)}
              />
            </label>

            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button className="zf-btn" onClick={onClose}>
                取消
              </button>
              <button
                className="zf-btn zf-btn-primary"
                disabled={submitting}
                onClick={() => void submit()}
              >
                <IconRefresh size={13} /> {submitting ? "正在跳转…" : "确认回跳并重新入队"}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
