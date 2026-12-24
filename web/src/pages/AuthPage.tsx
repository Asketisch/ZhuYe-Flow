import { useState, type FormEvent } from "react";
import { flowApi } from "../api/client";
import { IconMoon, IconSun } from "../components/ui/Icons";
import type { I18nDict, Locale } from "../i18n/translations";
import type { UserInfo } from "../types/flow";

interface Props {
  dict: I18nDict;
  theme?: "dark" | "light";
  locale?: Locale;
  onToggleTheme?: () => void;
  onToggleLocale?: () => void;
  onAuthenticated: (user: UserInfo) => void;
}

export function AuthPage({
  dict,
  theme = "dark",
  locale = "zh",
  onToggleTheme,
  onToggleLocale,
  onAuthenticated,
}: Props) {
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
      onAuthenticated(res.user);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main style={{ minHeight: "100vh", display: "grid", placeItems: "center", padding: "1.5rem", background: "var(--bg-canvas)" }}>
      <form className="zf-card" style={{ width: "100%", maxWidth: 420 }} onSubmit={handleSubmit}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "0.48rem", color: "var(--text-primary)", fontWeight: 700, fontSize: "0.94rem", letterSpacing: "-0.015em" }}>
            <span className="zf-brand-mark">Z</span>
            {dict.brand}
          </div>
          <div style={{ display: "flex", gap: 6 }}>
            {onToggleTheme && (
              <button className="zf-btn" type="button" style={{ padding: "0.22rem 0.5rem" }} onClick={onToggleTheme}>
                {theme === "dark" ? <IconSun size={13} /> : <IconMoon size={13} />}
              </button>
            )}
            {onToggleLocale && (
              <button className="zf-btn" type="button" style={{ padding: "0.22rem 0.5rem", fontSize: "0.75rem" }} onClick={onToggleLocale}>
                {locale === "zh" ? "EN" : "中文"}
              </button>
            )}
          </div>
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
