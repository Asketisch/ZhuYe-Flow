import { useCallback, useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { IssueHandoffRule, ThreadedCommentItem } from "../../types/flowRoadmap";

interface Props {
  projectId: string | null | undefined;
  issueId: string;
}

/** Issue 多态责任人指派、交接规则与线程化分层评论面板。 */
export function IssueCollabPanel({ projectId, issueId }: Props) {
  const [assigneeType, setAssigneeType] = useState<"user" | "agent_role" | "squad">("user");
  const [assigneeRef, setAssigneeRef] = useState("");
  const [commentBody, setCommentBody] = useState("");
  const [comments, setComments] = useState<ThreadedCommentItem[]>([]);
  const [rules, setRules] = useState<IssueHandoffRule[]>([]);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const cRes = await flowRoadmapApi.listThreadedComments(issueId, "all");
      setComments(cRes.items || []);
      if (projectId) {
        const rRes = await flowRoadmapApi.listHandoffRules(projectId);
        setRules(rRes.items || []);
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, [issueId, projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleAssign = async () => {
    setBusy(true);
    setStatus(null);
    try {
      await flowRoadmapApi.assignActor(issueId, {
        assignee_type: assigneeType,
        assignee_ref_id: assigneeRef.trim() || null,
      });
      setStatus("已更新责任人");
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleAddComment = async () => {
    if (!commentBody.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      await flowRoadmapApi.addThreadedComment(issueId, {
        body: commentBody.trim(),
        entry_kind: "human_comment",
        visibility: "internal",
      });
      setCommentBody("");
      await load();
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      style={{
        borderTop: "1px solid var(--border-alpha-md, var(--border-subtle))",
        paddingTop: "0.55rem",
        display: "grid",
        gap: 6,
      }}
    >
      <div style={{ fontSize: "0.74rem", fontWeight: 600, color: "var(--text-secondary)" }}>
        责任人 &amp; 线程评论 ({comments.length}) · 交接规则 ({rules.length})
      </div>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <select
          className="zf-input"
          value={assigneeType}
          onChange={(e) => setAssigneeType(e.target.value as "user" | "agent_role" | "squad")}
          style={{ fontSize: "0.74rem" }}
        >
          <option value="user">用户</option>
          <option value="agent_role">Agent 角色</option>
          <option value="squad">Squad</option>
        </select>
        <input
          className="zf-input"
          value={assigneeRef}
          onChange={(e) => setAssigneeRef(e.target.value)}
          placeholder="目标 ID / 角色键"
          style={{ flex: 1, minWidth: 120, fontSize: "0.74rem" }}
        />
        <button type="button" className="zf-btn" disabled={busy} onClick={() => void handleAssign()}>
          指派
        </button>
      </div>
      <div style={{ display: "flex", gap: 6 }}>
        <input
          className="zf-input"
          value={commentBody}
          onChange={(e) => setCommentBody(e.target.value)}
          placeholder="添加线程评论…"
          style={{ flex: 1, fontSize: "0.74rem" }}
        />
        <button type="button" className="zf-btn" disabled={busy || !commentBody.trim()} onClick={() => void handleAddComment()}>
          发送
        </button>
      </div>
      {status && <div style={{ fontSize: "0.72rem", color: "var(--text-secondary)" }}>{status}</div>}
      {comments.slice(0, 5).map((c) => (
        <div key={c.id} style={{ fontSize: "0.72rem", color: "var(--text-secondary)" }}>
          <span className="zf-badge" style={{ marginRight: 4, fontSize: "0.62rem" }}>{c.entry_kind}</span>
          {c.body}
        </div>
      ))}
    </div>
  );
}
