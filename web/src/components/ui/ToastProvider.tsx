import React, { createContext, useCallback, useContext, useRef, useState } from "react";
import { IconAlert, IconCheck, IconX } from "./Icons";

export type ToastKind = "success" | "error" | "info";

interface ToastItem {
  id: number;
  kind: ToastKind;
  message: string;
}

export interface ConfirmOptions {
  title: string;
  message: string;
  confirmLabel?: string;
  cancelLabel?: string;
  danger?: boolean;
}

interface UiFeedbackContextValue {
  notify: (kind: ToastKind, message: string) => void;
  success: (message: string) => void;
  error: (message: string) => void;
  info: (message: string) => void;
  confirm: (opts: ConfirmOptions) => Promise<boolean>;
}

const UiFeedbackContext = createContext<UiFeedbackContextValue | null>(null);

export function UiFeedbackProvider({ children }: { children: React.ReactNode }) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [confirmQueue, setConfirmQueue] = useState<
    Array<{ opts: ConfirmOptions; resolve: (ok: boolean) => void }>
  >([]);
  const seqRef = useRef(1);
  const pendingConfirm = confirmQueue[0] ?? null;

  const dismiss = useCallback((id: number) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const notify = useCallback((kind: ToastKind, message: string) => {
    const id = seqRef.current++;
    setToasts((prev) => [...prev.slice(-4), { id, kind, message }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, kind === "error" ? 6000 : 3800);
  }, []);

  const confirm = useCallback((opts: ConfirmOptions) => {
    return new Promise<boolean>((resolve) => {
      setConfirmQueue((prev) => [...prev, { opts, resolve }]);
    });
  }, []);

  const resolveConfirm = (ok: boolean) => {
    setConfirmQueue((prev) => {
      if (prev.length === 0) return prev;
      const [head, ...rest] = prev;
      head.resolve(ok);
      return rest;
    });
  };

  return (
    <UiFeedbackContext.Provider
      value={{
        notify,
        success: (m) => notify("success", m),
        error: (m) => notify("error", m),
        info: (m) => notify("info", m),
        confirm,
      }}
    >
      {children}

      {/* Floating Toast Stack */}
      {toasts.length > 0 && (
        <div
          aria-live="polite"
          style={{
            position: "fixed",
            right: 18,
            bottom: 18,
            zIndex: 999,
            display: "flex",
            flexDirection: "column",
            gap: 8,
            maxWidth: 400,
          }}
        >
          {toasts.map((t) => {
            const border =
              t.kind === "error"
                ? "var(--status-danger)"
                : t.kind === "success"
                  ? "var(--status-success)"
                  : "var(--accent-amber)";
            return (
              <div
                key={t.id}
                role="status"
                style={{
                  background: "var(--bg-elevated)",
                  border: `1px solid ${border}`,
                  borderRadius: "var(--radius-md)",
                  padding: "10px 12px",
                  display: "flex",
                  alignItems: "flex-start",
                  gap: 8,
                  boxShadow: "var(--shadow-card)",
                  fontSize: 12,
                  color: "var(--text-primary)",
                }}
              >
                <span style={{ color: border, marginTop: 1 }}>
                  {t.kind === "success" ? <IconCheck size={14} /> : <IconAlert size={14} />}
                </span>
                <span style={{ flex: 1, lineHeight: 1.45, wordBreak: "break-word" }}>
                  {t.message}
                </span>
                <button
                  onClick={() => dismiss(t.id)}
                  style={{
                    background: "none",
                    border: "none",
                    color: "var(--text-muted)",
                    cursor: "pointer",
                    padding: 0,
                  }}
                >
                  <IconX size={13} />
                </button>
              </div>
            );
          })}
        </div>
      )}

      {/* Confirmation Dialog */}
      {pendingConfirm && (
        <div
          onClick={() => resolveConfirm(false)}
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 1000,
            background: "rgba(0,0,0,0.62)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: 16,
          }}
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="zf-card"
            style={{ width: 420, maxWidth: "100%", padding: 18 }}
          >
            <div style={{ fontWeight: 700, fontSize: 15, marginBottom: 8 }}>
              {pendingConfirm.opts.title}
            </div>
            <div
              style={{
                fontSize: 13,
                color: "var(--text-muted)",
                lineHeight: 1.55,
                marginBottom: 16,
              }}
            >
              {pendingConfirm.opts.message}
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button className="zf-btn" onClick={() => resolveConfirm(false)}>
                {pendingConfirm.opts.cancelLabel ?? "Cancel"}
              </button>
              <button
                className={pendingConfirm.opts.danger ? "zf-btn zf-btn-danger" : "zf-btn zf-btn-primary"}
                onClick={() => resolveConfirm(true)}
              >
                {pendingConfirm.opts.confirmLabel ?? "Confirm"}
              </button>
            </div>
          </div>
        </div>
      )}
    </UiFeedbackContext.Provider>
  );
}

export function useUiFeedback(): UiFeedbackContextValue {
  const ctx = useContext(UiFeedbackContext);
  if (!ctx) {
    return {
      notify: () => {},
      success: () => {},
      error: () => {},
      info: () => {},
      confirm: async () => false,
    };
  }
  return ctx;
}
