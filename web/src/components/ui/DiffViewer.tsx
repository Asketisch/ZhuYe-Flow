import { useState } from "react";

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
  const maxLen = Math.max(oldLines.length, newLines.length);
  for (let i = 0; i < maxLen; i++) {
    const a = oldLines[i];
    const b = newLines[i];
    if (a === b && a !== undefined) {
      out.push(` ${a}`);
    } else {
      if (a !== undefined) out.push(`-${a}`);
      if (b !== undefined) out.push(`+${b}`);
    }
  }
  return out.join("\n");
}

export function DiffViewer({
  diffText,
  emptyLabel = "No changes detected.",
}: {
  diffText: string;
  emptyLabel?: string;
}) {
  const files = parseUnifiedDiff(diffText);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});

  if (files.length === 0) {
    return (
      <div style={{ padding: 16, fontSize: 12, color: "var(--text-muted)" }}>{emptyLabel}</div>
    );
  }

  return (
    <div style={{ display: "grid", gap: 10 }}>
      {files.map((file, idx) => {
        const isClosed = Boolean(collapsed[file.path]);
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
              <span>{file.path}</span>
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
                  return (
                    <div
                      key={li}
                      style={{
                        display: "grid",
                        gridTemplateColumns: "42px 42px 1fr",
                        background: bg,
                        color,
                        lineHeight: 1.55,
                        whiteSpace: "pre",
                      }}
                    >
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
