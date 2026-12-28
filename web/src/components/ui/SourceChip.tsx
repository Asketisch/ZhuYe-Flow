interface Props {
  kind: "run" | "issue" | "knowledge" | "mcp" | "gate" | "node";
  label: string;
  title?: string;
  onClick?: () => void;
}

const KIND_PREFIX: Record<Props["kind"], string> = {
  run: "RUN",
  issue: "ISSUE",
  knowledge: "KB",
  mcp: "MCP",
  gate: "GATE",
  node: "NODE",
};

/** 紧凑可点击溯源药丸：在结论/摘要旁显式标注事实来源，降低盲信风险。 */
export function SourceChip({ kind, label, title, onClick }: Props) {
  const inner = (
    <>
      <span
        style={{
          fontFamily: "var(--font-mono)",
          fontSize: "0.62rem",
          color: "var(--text-muted)",
          letterSpacing: "0.02em",
        }}
      >
        {KIND_PREFIX[kind]}
      </span>
      <span>{label}</span>
    </>
  );

  if (onClick) {
    return (
      <button
        type="button"
        className="zf-badge"
        title={title || `${KIND_PREFIX[kind]} · ${label}`}
        onClick={onClick}
        style={{
          cursor: "pointer",
          fontSize: "0.68rem",
          padding: "0.1rem 0.48rem",
          background: "var(--bg-subtle)",
        }}
      >
        {inner}
      </button>
    );
  }

  return (
    <span
      className="zf-badge"
      title={title || `${KIND_PREFIX[kind]} · ${label}`}
      style={{ fontSize: "0.68rem", padding: "0.1rem 0.48rem", background: "var(--bg-subtle)" }}
    >
      {inner}
    </span>
  );
}
