import React, { useRef, useState } from "react";
import { IconCheck, IconCopy } from "./Icons";
import { SelectionAssistPopover } from "./SelectionAssistPopover";

interface RichMarkdownProps {
  text?: string | null;
  onImportWorkflowToml?: (toml: string) => void;
  importLabel?: string;
  onAskAssist?: (snippet: string, action: "explain" | "summarize" | "steer") => void;
}

function safeHref(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.startsWith("//")) {
    return null;
  }
  if (
    trimmed.startsWith("http://") ||
    trimmed.startsWith("https://") ||
    trimmed.startsWith("/") ||
    trimmed.startsWith("#")
  ) {
    return trimmed;
  }
  return null;
}

function renderInline(line: string): React.ReactNode[] {
  const tokens = line.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\([^)]+\))/g);
  return tokens.map((tok, i) => {
    if (tok.startsWith("**") && tok.endsWith("**") && tok.length > 4) {
      return <strong key={i}>{tok.slice(2, -2)}</strong>;
    }
    if (tok.startsWith("`") && tok.endsWith("`") && tok.length > 2) {
      return (
        <code
          key={i}
          style={{
            background: "var(--bg-subtle)",
            border: "1px solid var(--border-subtle)",
            padding: "1px 5px",
            borderRadius: 4,
            fontFamily: "var(--font-mono)",
            fontSize: "0.9em",
          }}
        >
          {tok.slice(1, -1)}
        </code>
      );
    }
    const linkMatch = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(tok);
    if (linkMatch) {
      const href = safeHref(linkMatch[2]);
      if (href) {
        return (
          <a
            key={i}
            href={href}
            target={href.startsWith("http") ? "_blank" : undefined}
            rel="noopener noreferrer"
            style={{ color: "var(--accent-amber)", textDecoration: "underline" }}
          >
            {linkMatch[1]}
          </a>
        );
      }
    }
    return tok;
  });
}

function CodeFenceBlock({
  lang,
  code,
  onImportWorkflowToml,
  importLabel,
}: {
  lang: string;
  code: string;
  onImportWorkflowToml?: (toml: string) => void;
  importLabel?: string;
}) {
  const [copied, setCopied] = useState(false);
  const canImport =
    Boolean(onImportWorkflowToml) &&
    (lang.toLowerCase() === "toml" || (code.includes("[[nodes]]") && code.includes("key =")));

  const handleCopy = () => {
    navigator.clipboard?.writeText(code).catch(() => {});
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div
      style={{
        border: "1px solid var(--border-subtle)",
        borderRadius: 8,
        overflow: "hidden",
        margin: "8px 0",
        background: "var(--bg-canvas)",
      }}
    >
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          padding: "4px 10px",
          background: "var(--bg-surface)",
          borderBottom: "1px solid var(--border-subtle)",
          fontSize: 11,
          color: "var(--text-muted)",
        }}
      >
        <span style={{ fontFamily: "var(--font-mono)" }}>{lang || "code"}</span>
        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          {canImport && onImportWorkflowToml && (
            <button
              className="zf-btn zf-btn-primary"
              style={{ padding: "2px 8px", fontSize: 11 }}
              onClick={() => onImportWorkflowToml(code)}
            >
              {importLabel ?? "Import to Studio"}
            </button>
          )}
          <button
            className="zf-btn"
            style={{ padding: "2px 8px", fontSize: 11 }}
            onClick={handleCopy}
          >
            {copied ? <IconCheck size={12} /> : <IconCopy size={12} />}
            <span>{copied ? "OK" : "Copy"}</span>
          </button>
        </div>
      </div>
      <pre
        style={{
          margin: 0,
          padding: "10px 12px",
          overflow: "auto",
          maxHeight: 360,
          fontSize: 12,
          lineHeight: 1.5,
          fontFamily: "var(--font-mono)",
        }}
      >
        <code>{code}</code>
      </pre>
    </div>
  );
}

export function RichMarkdown({ text, onImportWorkflowToml, importLabel, onAskAssist }: RichMarkdownProps) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const safeText = typeof text === "string" ? text : "";
  if (!safeText) return null;
  const lines = safeText.replace(/\r\n/g, "\n").split("\n");
  const blocks: React.ReactNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    // Fenced code block
    const fence = /^```([a-zA-Z0-9_-]*)\s*$/.exec(line);
    if (fence) {
      const lang = fence[1] ?? "";
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i].startsWith("```")) {
        codeLines.push(lines[i]);
        i++;
      }
      i++; // skip closing fence
      blocks.push(
        <CodeFenceBlock
          key={`code-${i}`}
          lang={lang}
          code={codeLines.join("\n")}
          onImportWorkflowToml={onImportWorkflowToml}
          importLabel={importLabel}
        />
      );
      continue;
    }

    // Blank line
    if (!line.trim()) {
      i++;
      continue;
    }

    // Horizontal rule
    if (/^---+$/.test(line.trim())) {
      blocks.push(
        <hr
          key={`hr-${i}`}
          style={{ border: "none", borderTop: "1px solid var(--border-subtle)", margin: "8px 0" }}
        />
      );
      i++;
      continue;
    }

    // Headings
    const heading = /^(#{1,4})\s+(.*)$/.exec(line);
    if (heading) {
      const level = heading[1].length;
      const fontSize = level === 1 ? 16 : level === 2 ? 14 : 13;
      blocks.push(
        <div
          key={`h-${i}`}
          style={{ fontWeight: 700, fontSize, marginTop: 8, marginBottom: 4 }}
        >
          {renderInline(heading[2])}
        </div>
      );
      i++;
      continue;
    }

    // Blockquote
    if (line.startsWith("> ")) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].startsWith("> ")) {
        quoteLines.push(lines[i].slice(2));
        i++;
      }
      blocks.push(
        <blockquote
          key={`bq-${i}`}
          style={{
            margin: "6px 0",
            padding: "4px 10px",
            borderLeft: "3px solid var(--accent-amber)",
            background: "var(--bg-subtle)",
            borderRadius: "0 6px 6px 0",
            color: "var(--text-muted)",
          }}
        >
          {quoteLines.map((ql, qi) => (
            <div key={qi}>{renderInline(ql)}</div>
          ))}
        </blockquote>
      );
      continue;
    }

    // Markdown table
    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      /^\s*\|?[\s:-]+\|/.test(lines[i + 1])
    ) {
      const splitRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, "")
          .replace(/\|$/, "")
          .split("|")
          .map((c) => c.trim());
      const headers = splitRow(line);
      i += 2; // skip header & separator
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        rows.push(splitRow(lines[i]));
        i++;
      }
      blocks.push(
        <div key={`tbl-${i}`} style={{ overflowX: "auto", margin: "8px 0" }}>
          <table className="zf-table">
            <thead>
              <tr>
                {headers.map((h, hi) => (
                  <th key={hi}>{renderInline(h)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, ri) => (
                <tr key={ri}>
                  {headers.map((_, ci) => (
                    <td key={ci}>{renderInline(row[ci] ?? "")}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
      continue;
    }

    // Lists
    if (/^\s*([-*]|\d+\.)\s+/.test(line)) {
      const ordered = /^\s*\d+\./.test(line);
      const items: string[] = [];
      while (i < lines.length && /^\s*([-*]|\d+\.)\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*([-*]|\d+\.)\s+/, ""));
        i++;
      }
      const Tag = ordered ? "ol" : "ul";
      blocks.push(
        <Tag
          key={`list-${i}`}
          style={{ margin: "4px 0", paddingLeft: 20, display: "grid", gap: 3 }}
        >
          {items.map((item, idx) => (
            <li key={idx}>{renderInline(item)}</li>
          ))}
        </Tag>
      );
      continue;
    }

    // Paragraph
    blocks.push(
      <p key={`p-${i}`} style={{ margin: "3px 0" }}>
        {renderInline(line)}
      </p>
    );
    i++;
  }

  return (
    <div ref={rootRef} style={{ fontSize: 13, lineHeight: 1.58 }}>
      <SelectionAssistPopover containerRef={rootRef} onSelectAction={onAskAssist} />
      {blocks}
    </div>
  );
}
