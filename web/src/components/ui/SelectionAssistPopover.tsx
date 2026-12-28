import { useEffect, useState } from "react";

interface Props {
  containerRef: React.RefObject<HTMLElement | null>;
  explainLabel?: string;
  summarizeLabel?: string;
  steerLabel?: string;
  onSelectAction?: (snippet: string, action: "explain" | "summarize" | "steer") => void;
}

/** 划词上下文浮层：选中容器内文本后弹出 Explain / Summarize / Steer 快捷动作，Esc 关闭。 */
export function SelectionAssistPopover({
  containerRef,
  explainLabel = "Explain",
  summarizeLabel = "Summarize",
  steerLabel = "Turn into steer",
  onSelectAction,
}: Props) {
  const [state, setState] = useState<{ text: string; top: number; left: number } | null>(null);

  useEffect(() => {
    if (!onSelectAction) return;

    const updateSelection = () => {
      const root = containerRef.current;
      if (!root) {
        setState(null);
        return;
      }
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
        setState(null);
        return;
      }
      const text = sel.toString().trim();
      if (text.length < 3 || text.length > 2000) {
        setState(null);
        return;
      }
      const range = sel.getRangeAt(0);
      if (!root.contains(range.commonAncestorContainer)) {
        setState(null);
        return;
      }
      const rect = range.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) {
        setState(null);
        return;
      }
      const top = Math.max(8, rect.top - 40);
      const left = Math.max(12, Math.min(window.innerWidth - 260, rect.left));
      setState({ text, top, left });
    };

    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setState(null);
      }
    };

    document.addEventListener("mouseup", updateSelection);
    document.addEventListener("keyup", updateSelection);
    window.addEventListener("keydown", onKey);
    window.addEventListener("scroll", () => setState(null), true);
    return () => {
      document.removeEventListener("mouseup", updateSelection);
      document.removeEventListener("keyup", updateSelection);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", () => setState(null), true);
    };
  }, [containerRef, onSelectAction]);

  if (!state || !onSelectAction) return null;

  const fire = (action: "explain" | "summarize" | "steer") => {
    onSelectAction(state.text, action);
    setState(null);
    window.getSelection()?.removeAllRanges();
  };

  return (
    <div
      role="toolbar"
      aria-label="Selection assist"
      className="zf-card"
      style={{
        position: "fixed",
        top: state.top,
        left: state.left,
        zIndex: 450,
        padding: "0.24rem",
        display: "flex",
        gap: 4,
        borderColor: "var(--border-strong)",
        background: "var(--surface-popup, var(--bg-surface))",
      }}
      onMouseDown={(e) => e.preventDefault()}
    >
      <button type="button" className="zf-btn" style={{ fontSize: "0.7rem", padding: "0.14rem 0.48rem" }} onClick={() => fire("explain")}>
        {explainLabel}
      </button>
      <button type="button" className="zf-btn" style={{ fontSize: "0.7rem", padding: "0.14rem 0.48rem" }} onClick={() => fire("summarize")}>
        {summarizeLabel}
      </button>
      <button type="button" className="zf-btn zf-btn-primary" style={{ fontSize: "0.7rem", padding: "0.14rem 0.48rem" }} onClick={() => fire("steer")}>
        {steerLabel}
      </button>
    </div>
  );
}
