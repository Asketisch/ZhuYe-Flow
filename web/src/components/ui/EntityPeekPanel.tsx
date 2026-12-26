import { useEffect, useState } from "react";
import { IconX } from "./Icons";

export type PeekMode = "side" | "modal" | "full";

interface Props {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}

/** 三模态对象窥视面板：支持 side-peek / modal / full 一键切换，严格遵守 Escape 关闭栈顶语义。 */
export function EntityPeekPanel({ title, onClose, children }: Props) {
  const [mode, setMode] = useState<PeekMode>("side");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const panelStyle: React.CSSProperties =
    mode === "full"
      ? { position: "fixed", inset: 16, zIndex: "var(--z-modal, 1000)" as unknown as number, overflowY: "auto" }
      : mode === "modal"
        ? { width: "min(820px, 92vw)", maxHeight: "88vh", overflowY: "auto" }
        : { position: "fixed", top: 0, right: 0, bottom: 0, width: "min(540px, 94vw)", borderRadius: 0, overflowY: "auto" };

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        zIndex: "var(--z-drawer, 401)" as unknown as number,
        background: "rgba(0, 0, 0, 0.45)",
        display: mode === "modal" ? "grid" : "block",
        placeItems: mode === "modal" ? "center" : undefined,
      }}
      onClick={onClose}
    >
      <div
        className="zf-card"
        style={{ ...panelStyle, display: "grid", gap: "0.75rem", alignContent: "start" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <strong style={{ fontSize: "0.95rem" }}>{title}</strong>
          <div style={{ display: "flex", gap: 4 }}>
            {(["side", "modal", "full"] as const).map((m) => (
              <button
                key={m}
                type="button"
                className={`zf-btn ${mode === m ? "zf-btn-primary" : ""}`}
                style={{ fontSize: "0.7rem", padding: "0.14rem 0.45rem" }}
                onClick={() => setMode(m)}
              >
                {m}
              </button>
            ))}
            <button type="button" className="zf-btn" style={{ padding: "0.14rem 0.45rem" }} onClick={onClose}>
              <IconX size={13} />
            </button>
          </div>
        </div>
        {children}
      </div>
    </div>
  );
}
