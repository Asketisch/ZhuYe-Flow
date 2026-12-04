import { useState, type FormEvent } from "react";
import { flowApi, setStoredSession } from "../api/client";
import type { I18nDict } from "../i18n/translations";
import type { UserInfo } from "../types/flow";

interface Props {
  dict: I18nDict;
  onAuthenticated: (user: UserInfo) => void;
}

export function AuthPage({ dict, onAuthenticated }: Props) {
  const [mode, setMode] = useState<"login" | "register">("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const res =
        mode === "login"
          ? await flowApi.login(email, password)
          : await flowApi.register(email, displayName || email.split("@")[0], password);
      setStoredSession(res.access_token, res.refresh_token);
      onAuthenticated(res.user);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main style={{ minHeight: "100vh", display: "grid", placeItems: "center", padding: "1.5rem" }}>
      <form className="zf-card" style={{ width: "100%", maxWidth: 420 }} onSubmit={handleSubmit}>
        <div style={{ color: "var(--accent-amber)", fontWeight: 700, fontSize: "0.9rem" }}>
          {dict.brand}
        </div>
        <h2 style={{ margin: "0.35rem 0 1rem" }}>
          {mode === "login" ? dict.loginTitle : dict.registerTitle}
        </h2>
        <div style={{ display: "grid", gap: "0.85rem" }}>
          {mode === "register" && (
            <label style={{ display: "grid", gap: 4, fontSize: "0.85rem" }}>
              <span>{dict.displayName}</span>
              <input
                className="zf-input"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                required
              />
            </label>
          )}
          <label style={{ display: "grid", gap: 4, fontSize: "0.85rem" }}>
            <span>{dict.email}</span>
            <input
              className="zf-input"
              type="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              required
            />
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.85rem" }}>
            <span>{dict.password}</span>
            <input
              className="zf-input"
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              minLength={6}
              required
            />
          </label>
          {error && (
            <div style={{ color: "var(--status-danger)", fontSize: "0.84rem" }}>{error}</div>
          )}
          <button className="zf-btn zf-btn-primary" type="submit" disabled={busy}>
            {mode === "login" ? dict.signIn : dict.signUp}
          </button>
          <button
            className="zf-btn"
            type="button"
            onClick={() => {
              setMode(mode === "login" ? "register" : "login");
              setError(null);
            }}
          >
            {mode === "login" ? dict.switchToRegister : dict.switchToLogin}
          </button>
        </div>
      </form>
    </main>
  );
}
