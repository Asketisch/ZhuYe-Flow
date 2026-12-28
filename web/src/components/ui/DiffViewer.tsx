import { useRef, useState } from "react";
import type { ReviewCommentItem } from "../../utils/reviewComments";
import { SelectionAssistPopover } from "./SelectionAssistPopover";

export interface ParsedDiffFile {
  path: string;
  additions: number;
  deletions: number;
  lines: Array<{
    kind: "header" | "hunk" | "add" | "del" | "ctx";
    text: string;
    oldNum?: number;
    newNum?: number;
  }>;
}

export function parseUnifiedDiff(raw: string): ParsedDiffFile[] {
  if (!raw || !raw.trim()) return [];
  const files: ParsedDiffFile[] = [];
  let current: ParsedDiffFile | null = null;
  let oldLine = 0;
  let newLine = 0;

  for (const line of raw.replace(/\r\n/g, "\n").split("\n")) {
    if (line.startsWith("diff --git ")) {
      const m = / b\/(.+)$/.exec(line);
      current = {
        path: m ? m[1] : line.replace("diff --git ", ""),
        additions: 0,
        deletions: 0,
        lines: [],
      };
      files.push(current);
      continue;
    }
    if (!current) {
      current = { path: "patch", additions: 0, deletions: 0, lines: [] };
      files.push(current);
    }
    if (line.startsWith("index ") || line.startsWith("--- ") || line.startsWith("+++ ")) {
      current.lines.push({ kind: "header", text: line });
      continue;
    }
    const hunkMatch = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunkMatch) {
      oldLine = Number(hunkMatch[1]);
      newLine = Number(hunkMatch[2]);
      current.lines.push({ kind: "hunk", text: line });
      continue;
    }
    if (line.startsWith("+")) {
      current.additions++;
      current.lines.push({ kind: "add", text: line, newNum: newLine++ });
    } else if (line.startsWith("-")) {
      current.deletions++;
      current.lines.push({ kind: "del", text: line, oldNum: oldLine++ });
    } else {
      current.lines.push({ kind: "ctx", text: line, oldNum: oldLine++, newNum: newLine++ });
    }
  }
  return files;
}

export function buildSimpleLineDiff(oldText: string, newText: string, fileLabel = "workflow.toml"): string {
  const oldLines = oldText.replace(/\r\n/g, "\n").split("\n");
  const newLines = newText.replace(/\r\n/g, "\n").split("\n");
  const out: string[] = [
    `diff --git a/${fileLabel} b/${fileLabel}`,
    `--- a/${fileLabel}`,
    `+++ b/${fileLabel}`,
    `@@ -1,${oldLines.length} +1,${newLines.length} @@`,
  ];
  let prefix = 0;
  while (
    prefix < oldLines.length &&
    prefix < newLines.length &&
    oldLines[prefix] === newLines[prefix]
  ) {
    out.push(` ${oldLines[prefix]}`);
    prefix++;
  }
  let oldEnd = oldLines.length;
  let newEnd = newLines.length;
  const suffix: string[] = [];
  while (
    oldEnd > prefix &&
    newEnd > prefix &&
    oldLines[oldEnd - 1] === newLines[newEnd - 1]
  ) {
    suffix.push(` ${oldLines[oldEnd - 1]}`);
    oldEnd--;
    newEnd--;
  }
  const aMid = oldLines.slice(prefix, oldEnd);
  const bMid = newLines.slice(prefix, newEnd);
  const m = aMid.length;
  const n = bMid.length;
  if (m === 0 && n === 0) {
    // 无中间差异
  } else if (m * n <= 250_000) {
    const dp: Int32Array[] = Array.from({ length: m + 1 }, () => new Int32Array(n + 1));
    for (let i = m - 1; i >= 0; i--) {
      for (let j = n - 1; j >= 0; j--) {
        dp[i][j] =
          aMid[i] === bMid[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < m && j < n) {
      if (aMid[i] === bMid[j]) {
        out.push(` ${aMid[i]}`);
        i++;
        j++;
      } else if (dp[i + 1][j] >= dp[i][j + 1]) {
        out.push(`-${aMid[i]}`);
        i++;
      } else {
        out.push(`+${bMid[j]}`);
        j++;
      }
    }
    while (i < m) out.push(`-${aMid[i++]}`);
    while (j < n) out.push(`+${bMid[j++]}`);
  } else {
    for (const line of aMid) out.push(`-${line}`);
    for (const line of bMid) out.push(`+${line}`);
  }
  for (let k = suffix.length - 1; k >= 0; k--) out.push(suffix[k]);
  return out.join("\n");
}

export function DiffViewer({
  diffText,
  emptyLabel = "No changes detected.",
  comments,
  onAddComment,
  onRemoveComment,
  onAskAssist,
}: {
  diffText: string;
  emptyLabel?: string;
  comments?: ReviewCommentItem[];
  onAddComment?: (item: Omit<ReviewCommentItem, "id">) => void;
  onRemoveComment?: (id: string) => void;
  onAskAssist?: (snippet: string, action: "explain" | "summarize" | "steer") => void;
}) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const files = parseUnifiedDiff(diffText);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);
  const [draftTarget, setDraftTarget] = useState<{
    key: string;
    filePath: string;
    side: "old" | "new";
    lineNumber: number;
    codeLine: string;
  } | null>(null);
  const [draftText, setDraftText] = useState("");

  if (files.length === 0) {
    return (
      <div style={{ padding: 16, fontSize: 12, color: "var(--text-muted)" }}>{emptyLabel}</div>
    );
  }

  function submitDraft() {
    if (!draftTarget || !onAddComment) return;
    const trimmed = draftText.trim();
    if (!trimmed) return;
    onAddComment({
      filePath: draftTarget.filePath,
      side: draftTarget.side,
      lineNumber: draftTarget.lineNumber,
      codeLine: draftTarget.codeLine,
      text: trimmed,
    });
    setDraftText("");
    setDraftTarget(null);
  }

  return (
    <div ref={rootRef} style={{ display: "grid", gap: 10 }}>
      <SelectionAssistPopover containerRef={rootRef} onSelectAction={onAskAssist} />
      {files.map((file, idx) => {
        const isClosed = Boolean(collapsed[file.path]);
        const fileCommentCount = (comments ?? []).filter((c) => c.filePath === file.path).length;
        return (
          <div
            key={`${file.path}-${idx}`}
            style={{
              border: "1px solid var(--border-subtle)",
              borderRadius: 8,
              overflow: "hidden",
              background: "var(--bg-canvas)",
            }}
          >
            <button
              onClick={() => setCollapsed((p) => ({ ...p, [file.path]: !isClosed }))}
              style={{
                width: "100%",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                padding: "7px 12px",
                background: "var(--bg-surface)",
                border: "none",
                borderBottom: isClosed ? "none" : "1px solid var(--border-subtle)",
                color: "var(--text-primary)",
                cursor: "pointer",
                fontSize: 12,
                fontFamily: "var(--font-mono)",
              }}
            >
              <span>
                {file.path}
                {fileCommentCount > 0 && (
                  <span
                    className="zf-badge"
                    style={{ marginLeft: 8, fontSize: 10, padding: "0 6px", color: "var(--accent-amber)" }}
                  >
                    {fileCommentCount} 条批注
                  </span>
                )}
              </span>
              <span style={{ display: "flex", gap: 8, fontSize: 11 }}>
                <span style={{ color: "var(--status-success)" }}>+{file.additions}</span>
                <span style={{ color: "var(--status-danger)" }}>-{file.deletions}</span>
              </span>
            </button>
            {!isClosed && (
              <div style={{ overflowX: "auto", fontFamily: "var(--font-mono)", fontSize: 11.5 }}>
                {file.lines.map((l, li) => {
                  const bg =
                    l.kind === "add"
                      ? "rgba(52, 211, 153, 0.12)"
                      : l.kind === "del"
                        ? "rgba(248, 113, 113, 0.13)"
                        : l.kind === "hunk"
                          ? "rgba(96, 165, 250, 0.10)"
                          : "transparent";
                  const color =
                    l.kind === "add"
                      ? "var(--status-success)"
                      : l.kind === "del"
                        ? "var(--status-danger)"
                        : l.kind === "hunk"
                          ? "var(--status-running)"
                          : l.kind === "header"
                            ? "var(--text-muted)"
                            : "var(--text-primary)";
                  const commentable = l.kind === "add" || l.kind === "del" || l.kind === "ctx";
                  const side: "old" | "new" = l.kind === "del" ? "old" : "new";
                  const lineNumber = side === "old" ? (l.oldNum ?? 0) : (l.newNum ?? 0);
                  const rowKey = `${file.path}:${idx}:${li}`;
                  const lineComments = commentable && comments
                    ? comments.filter(
                        (c) =>
                          c.filePath === file.path &&
                          c.side === side &&
                          c.lineNumber === lineNumber,
                      )
                    : [];
                  const isDraftHere = draftTarget?.key === rowKey;
                  const canComment = Boolean(onAddComment && commentable && lineNumber > 0);
                  const showPlus = canComment && hoveredKey === rowKey;

                  return (
                    <div key={li}>
                      <div
                        onMouseEnter={() => setHoveredKey(rowKey)}
                        onMouseLeave={() => setHoveredKey((k) => (k === rowKey ? null : k))}
                        onFocus={() => setHoveredKey(rowKey)}
                        style={{
                          display: "grid",
                          gridTemplateColumns: onAddComment ? "22px 42px 42px 1fr" : "42px 42px 1fr",
                          background: bg,
                          color,
                          lineHeight: 1.55,
                          whiteSpace: "pre",
                          alignItems: "stretch",
                        }}
                      >
                        {onAddComment && (
                          <span
                            style={{
                              display: "flex",
                              alignItems: "center",
                              justifyContent: "center",
                              userSelect: "none",
                            }}
                          >
                            {canComment && (
                              <button
                                type="button"
                                title="在此行添加审查批注"
                                aria-label={`在 ${file.path} 第 ${lineNumber} 行添加批注`}
                                onFocus={() => setHoveredKey(rowKey)}
                                onClick={() => {
                                  setDraftTarget({
                                    key: rowKey,
                                    filePath: file.path,
                                    side,
                                    lineNumber,
                                    codeLine: l.text.replace(/^[+\- ]/, ""),
                                  });
                                  setDraftText("");
                                }}
                                style={{
                                  width: 16,
                                  height: 16,
                                  padding: 0,
                                  lineHeight: 1,
                                  borderRadius: 4,
                                  border: "1px solid var(--accent-amber)",
                                  background: "var(--bg-surface)",
                                  color: "var(--accent-amber)",
                                  cursor: "pointer",
                                  fontSize: 12,
                                  fontWeight: 700,
                                  opacity: showPlus ? 1 : 0,
                                }}
                              >
                                +
                              </button>
                            )}
                          </span>
                        )}
                        <span
                          style={{
                            padding: "0 6px",
                            color: "var(--text-muted)",
                            opacity: 0.65,
                            textAlign: "right",
                            userSelect: "none",
                          }}
                        >
                          {l.oldNum ?? ""}
                        </span>
                        <span
                          style={{
                            padding: "0 6px",
                            color: "var(--text-muted)",
                            opacity: 0.65,
                            textAlign: "right",
                            userSelect: "none",
                          }}
                        >
                          {l.newNum ?? ""}
                        </span>
                        <span style={{ padding: "0 8px" }}>{l.text || " "}</span>
                      </div>

                      {lineComments.map((c) => (
                        <div
                          key={c.id}
                          style={{
                            padding: "5px 12px 5px 46px",
                            background: "var(--bg-surface)",
                            borderTop: "1px dashed var(--border-subtle)",
                            borderBottom: "1px dashed var(--border-subtle)",
                            fontFamily: "var(--font-sans, inherit)",
                            fontSize: 12,
                            display: "flex",
                            justifyContent: "space-between",
                            gap: 8,
                            alignItems: "flex-start",
                            whiteSpace: "pre-wrap",
                          }}
                        >
                          <span>
                            <span className="zf-badge" style={{ marginRight: 6, fontSize: 10 }}>
                              {c.side === "old" ? "旧" : "新"} L{c.lineNumber}
                            </span>
                            {c.text}
                          </span>
                          {onRemoveComment && (
                            <button
                              type="button"
                              className="zf-btn"
                              style={{ fontSize: 10, padding: "1px 6px", flexShrink: 0 }}
                              onClick={() => onRemoveComment(c.id)}
                            >
                              删除
                            </button>
                          )}
                        </div>
                      ))}

                      {isDraftHere && (
                        <div
                          style={{
                            padding: "8px 12px 8px 46px",
                            background: "var(--bg-subtle)",
                            borderTop: "1px solid var(--accent-amber)",
                            borderBottom: "1px solid var(--accent-amber)",
                            display: "grid",
                            gap: 6,
                            fontFamily: "var(--font-sans, inherit)",
                          }}
                        >
                          <textarea
                            autoFocus
                            className="zf-textarea"
                            rows={2}
                            style={{ fontSize: 12 }}
                            placeholder={`对 ${file.path} (${side === "old" ? "旧行" : "新行"} L${lineNumber}) 添加批注（⌘/Ctrl+Enter 提交）…`}
                            value={draftText}
                            onChange={(e) => setDraftText(e.target.value)}
                            onKeyDown={(e) => {
                              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                                e.preventDefault();
                                submitDraft();
                              } else if (e.key === "Escape") {
                                setDraftTarget(null);
                              }
                            }}
                          />
                          <div style={{ display: "flex", gap: 6, justifyContent: "flex-end" }}>
                            <button
                              type="button"
                              className="zf-btn"
                              style={{ fontSize: 11, padding: "2px 8px" }}
                              onClick={() => {
                                setDraftTarget(null);
                                setDraftText("");
                              }}
                            >
                              取消
                            </button>
                            <button
                              type="button"
                              className="zf-btn zf-btn-primary"
                              style={{ fontSize: 11, padding: "2px 8px" }}
                              disabled={!draftText.trim()}
                              onClick={submitDraft}
                            >
                              添加批注
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
