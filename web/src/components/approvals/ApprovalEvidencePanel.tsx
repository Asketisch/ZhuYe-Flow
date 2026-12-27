import { useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { ApprovalEvidenceSummary } from "../../types/flowExt";

interface Props {
  approvalId: string;
  onOpenRun: (runId: string) => void;
  onLoaded?: (summary: ApprovalEvidenceSummary) => void;
}

/** 审批内联证据包：停滞原因、流转去向、门禁 findings、交付产物与沙箱 HTML 预览。 */
export function ApprovalEvidencePanel({ approvalId, onOpenRun, onLoaded }: Props) {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [evidence, setEvidence] = useState<ApprovalEvidenceSummary | null>(null);
  const [previewSrc, setPreviewSrc] = useState<string | null>(null);

  async function fetchEvidence() {
    setLoading(true);
    setErr(null);
    try {
      const res = await flowExtApi.getApprovalEvidence(approvalId);
      setEvidence(res);
      onLoaded?.(res);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }

  async function toggle() {
    const next = !open;
    setOpen(next);
    if (next && !evidence && !loading) {
      await fetchEvidence();
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.45rem" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <button className="zf-btn" style={{ fontSize: "0.75rem", padding: "0.22rem 0.6rem" }} onClick={() => void toggle()}>
          {open ? "收起证据包" : "展开审批证据包"}
        </button>
        {open && (
          <button
            className="zf-btn"
            style={{ fontSize: "0.72rem", padding: "0.2rem 0.5rem" }}
            disabled={loading}
            onClick={() => void fetchEvidence()}
          >
            {loading ? "刷新中…" : "刷新证据"}
          </button>
        )}
        {evidence?.source_issue_seq != null && (
          <span className="zf-badge" style={{ fontSize: "0.7rem" }}>
            需求 #{evidence.source_issue_seq}
            {evidence.clarification_comment_count
              ? ` · 含 ${evidence.clarification_comment_count} 条澄清记录`
              : " · 派发时无澄清记录"}
          </span>
        )}
        {evidence?.turns_exhausted && (
          <span className="zf-badge" style={{ color: "var(--status-danger)", borderColor: "var(--status-danger)", fontSize: "0.7rem" }}>
            自循环轮次已耗尽
          </span>
        )}
      </div>

      {open && (
        <div
          style={{
            padding: "0.7rem",
            borderRadius: "var(--radius-sm)",
            background: "var(--bg-subtle)",
            border: "1px solid var(--border-subtle)",
            display: "grid",
            gap: "0.55rem",
            fontSize: "0.78rem",
          }}
        >
          {loading && <div style={{ color: "var(--text-muted)" }}>正在聚合证据包…</div>}
          {err && <div style={{ color: "var(--status-danger)" }}>{err}</div>}
          {evidence && (
            <>
              <div style={{ lineHeight: 1.55 }}>
                <strong>停滞原因与流转去向：</strong>
                <span style={{ color: "var(--text-secondary)" }}>{evidence.wait_reason}</span>
              </div>

              {(evidence.work_branch || evidence.has_workspace_diff || evidence.preview_url) && (
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                  {evidence.work_branch && (
                    <span className="zf-badge" style={{ fontFamily: "var(--font-mono)", fontSize: "0.68rem" }}>
                      branch: {evidence.work_branch}
                    </span>
                  )}
                  {evidence.git_head_sha && (
                    <span className="zf-badge" style={{ fontFamily: "var(--font-mono)", fontSize: "0.68rem" }}>
                      head: {evidence.git_head_sha.slice(0, 8)}
                    </span>
                  )}
                  {evidence.has_workspace_diff && (
                    <button
                      className="zf-btn"
                      style={{ fontSize: "0.72rem", padding: "0.18rem 0.5rem" }}
                      onClick={() => onOpenRun(evidence.run_id)}
                    >
                      查看工作区 Diff →
                    </button>
                  )}
                  {evidence.preview_url && (
                    <button
                      className="zf-btn"
                      style={{ fontSize: "0.72rem", padding: "0.18rem 0.5rem" }}
                      onClick={() =>
                        setPreviewSrc(previewSrc === evidence.preview_url ? null : evidence.preview_url ?? null)
                      }
                    >
                      {previewSrc === evidence.preview_url ? "关闭站点预览" : "内联预览构建站点"}
                    </button>
                  )}
                </div>
              )}

              {(evidence.gate_summary || (evidence.gate_findings && evidence.gate_findings.length > 0)) && (
                <div style={{ display: "grid", gap: 4 }}>
                  <strong>门禁判断依据：</strong>
                  {evidence.gate_summary && (
                    <div style={{ color: "var(--text-secondary)" }}>{evidence.gate_summary}</div>
                  )}
                  {evidence.gate_findings?.map((f, idx) => (
                    <div
                      key={idx}
                      style={{
                        padding: "0.38rem 0.55rem",
                        borderRadius: 6,
                        background: "var(--bg-surface)",
                        border: "1px solid var(--border-subtle)",
                        display: "grid",
                        gap: 2,
                      }}
                    >
                      <div style={{ display: "flex", gap: 6, alignItems: "baseline", flexWrap: "wrap" }}>
                        {f.severity && <span className="zf-badge" style={{ fontSize: "0.65rem" }}>{f.severity}</span>}
                        <span style={{ fontWeight: 600 }}>{f.title}</span>
                      </div>
                      {f.evidence && (
                        <code style={{ fontSize: "0.72rem", color: "var(--text-muted)", whiteSpace: "pre-wrap" }}>
                          {f.evidence}
                        </code>
                      )}
                    </div>
                  ))}
                </div>
              )}

              {evidence.artifacts && evidence.artifacts.length > 0 && (
                <div style={{ display: "grid", gap: 4 }}>
                  <strong>关联产物 ({evidence.artifacts.length})：</strong>
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {evidence.artifacts.map((art) => (
                      <div key={art.id} style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>
                        <span className="zf-badge" style={{ fontSize: "0.7rem" }}>
                          {art.name} ({Math.max(1, Math.round(art.size_bytes / 1024))}KB)
                        </span>
                        {art.is_html_preview && (
                          <button
                            className="zf-btn"
                            style={{ fontSize: "0.68rem", padding: "0.1rem 0.4rem" }}
                            onClick={() =>
                              setPreviewSrc(previewSrc === art.preview_url ? null : art.preview_url)
                            }
                          >
                            {previewSrc === art.preview_url ? "收起 HTML" : "沙箱预览 HTML"}
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {previewSrc && (
                <div style={{ border: "1px solid var(--border-strong)", borderRadius: 6, overflow: "hidden", background: "#fff" }}>
                  <iframe
                    title="沙箱产物预览"
                    src={previewSrc}
                    sandbox=""
                    referrerPolicy="no-referrer"
                    style={{ width: "100%", height: 320, border: "none", display: "block" }}
                  />
                </div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
