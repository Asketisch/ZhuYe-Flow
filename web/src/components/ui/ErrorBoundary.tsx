import React from "react";
import { getDict, type Locale } from "../../i18n/translations";

interface State {
  error: Error | null;
}

function currentLocale(): Locale {
  try {
    return typeof localStorage !== "undefined" && localStorage.getItem("zf_locale") === "en"
      ? "en"
      : "zh";
  } catch {
    return "zh";
  }
}

export class ErrorBoundary extends React.Component<{ children: React.ReactNode }, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    console.error("[ZhuYe-Flow ErrorBoundary]", error, info.componentStack);
  }

  render() {
    if (!this.state.error) {
      return this.props.children;
    }
    const dict = getDict(currentLocale());
    return (
      <div
        style={{
          minHeight: "100vh",
          display: "grid",
          placeItems: "center",
          padding: 24,
          background: "var(--bg-canvas)",
          color: "var(--text-primary)",
        }}
      >
        <div className="zf-card" style={{ maxWidth: 520, width: "100%", display: "grid", gap: 12 }}>
          <h3 style={{ margin: 0, color: "var(--status-danger)" }}>{dict.errorBoundaryTitle}</h3>
          <p style={{ margin: 0, fontSize: "0.86rem", color: "var(--text-muted)" }}>
            {dict.errorBoundaryDesc}
          </p>
          <pre
            style={{
              margin: 0,
              padding: 10,
              borderRadius: 6,
              background: "var(--bg-subtle)",
              fontSize: "0.76rem",
              fontFamily: "var(--font-mono)",
              overflowX: "auto",
              whiteSpace: "pre-wrap",
              wordBreak: "break-word",
            }}
          >
            {this.state.error.message || String(this.state.error)}
          </pre>
          <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
            <button className="zf-btn" onClick={() => this.setState({ error: null })}>
              {dict.errorBoundaryRetry}
            </button>
            <button
              className="zf-btn zf-btn-primary"
              onClick={() => window.location.reload()}
            >
              {dict.errorBoundaryReload}
            </button>
          </div>
        </div>
      </div>
    );
  }
}
