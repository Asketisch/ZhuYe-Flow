import { useEffect, useState } from "react";
import { clearStoredSession, flowApi, getStoredToken } from "./api/client";
import { getDict, type Locale } from "./i18n/translations";
import { ApprovalsPage } from "./pages/ApprovalsPage";
import { AuthPage } from "./pages/AuthPage";
import { CatalogVaultPage } from "./pages/CatalogVaultPage";
import { DashboardPage } from "./pages/DashboardPage";
import { RunInspectorPage } from "./pages/RunInspectorPage";
import { StudioPage } from "./pages/StudioPage";
import type {
  AgentRoleRow,
  ApprovalRecord,
  HarnessDescriptor,
  ProjectRecord,
  RunRecord,
  UserInfo,
  WorkflowRecord,
} from "./types/flow";

type TabKey = "dashboard" | "approvals" | "studio" | "runs" | "admin";

export function App() {
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [locale, setLocale] = useState<Locale>("zh");
  const [user, setUser] = useState<UserInfo | null>(null);
  const [authChecked, setAuthChecked] = useState(false);

  const [tab, setTab] = useState<TabKey>("dashboard");
  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null);
  const [workflows, setWorkflows] = useState<WorkflowRecord[]>([]);
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [roles, setRoles] = useState<AgentRoleRow[]>([]);
  const [harnesses, setHarnesses] = useState<HarnessDescriptor[]>([]);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);

  const dict = getDict(locale);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  async function refreshAll(pid = activeProjectId) {
    if (!getStoredToken()) return;
    try {
      const [pRes, appRes, hRes] = await Promise.all([
        flowApi.listProjects(),
        flowApi.listApprovals(true),
        flowApi.listHarnesses(),
      ]);
      setProjects(pRes.items);
      setApprovals(appRes.items);
      setHarnesses(hRes.items);
      const effectivePid = pid || pRes.items[0]?.id || null;
      if (!pid && effectivePid) setActiveProjectId(effectivePid);

      const [wfRes, rRes, roleRes] = await Promise.all([
        flowApi.listWorkflows(effectivePid || undefined),
        flowApi.listRuns(effectivePid || undefined),
        flowApi.listRoles(effectivePid || undefined),
      ]);
      setWorkflows(wfRes.items);
      setRuns(rRes.items);
      setRoles(roleRes.items);
    } catch {
      // 认证失效时会由 apiFetch 处理
    }
  }

  useEffect(() => {
    if (!getStoredToken()) {
      setAuthChecked(true);
      return;
    }
    flowApi
      .me()
      .then((u) => {
        setUser(u);
        return refreshAll();
      })
      .catch(() => clearStoredSession())
      .finally(() => setAuthChecked(true));
  }, []);

  useEffect(() => {
    if (user) {
      void refreshAll(activeProjectId);
    }
  }, [activeProjectId, user]);

  if (!authChecked) {
    return (
      <div style={{ minHeight: "100vh", display: "grid", placeItems: "center", color: "var(--text-muted)" }}>
        Loading ZhuYe-Flow...
      </div>
    );
  }

  if (!user) {
    return (
      <AuthPage
        dict={dict}
        onAuthenticated={(u) => {
          setUser(u);
          void refreshAll();
        }}
      />
    );
  }

  return (
    <div style={{ minHeight: "100vh", display: "grid", gridTemplateRows: "auto 1fr" }}>
      <header
        style={{
          borderBottom: "1px solid var(--border-subtle)",
          background: "var(--bg-surface)",
          padding: "0.75rem 1.25rem",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          flexWrap: "wrap",
          gap: "0.75rem",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "1rem", flexWrap: "wrap" }}>
          <strong style={{ color: "var(--accent-amber)", fontSize: "1.05rem" }}>
            {dict.brand}
          </strong>
          <nav style={{ display: "flex", gap: "0.4rem" }}>
            {(
              [
                ["dashboard", dict.navDashboard],
                ["approvals", `${dict.navApprovals} (${approvals.length})`],
                ["studio", dict.navStudio],
                ["runs", dict.navRuns],
                ["admin", dict.navAdmin],
              ] as Array<[TabKey, string]>
            ).map(([k, label]) => (
              <button
                key={k}
                className={`zf-btn ${tab === k ? "zf-btn-primary" : ""}`}
                onClick={() => setTab(k)}
              >
                {label}
              </button>
            ))}
          </nav>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "0.5rem" }}>
          <select
            className="zf-select"
            style={{ width: 170 }}
            value={activeProjectId || ""}
            onChange={(e) => setActiveProjectId(e.target.value || null)}
          >
            <option value="">{dict.projectLabel}</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>{p.name}</option>
            ))}
          </select>
          <button className="zf-btn" onClick={() => setTheme(theme === "dark" ? "light" : "dark")}>
            {theme === "dark" ? "Light" : "Dark"}
          </button>
          <button className="zf-btn" onClick={() => setLocale(locale === "zh" ? "en" : "zh")}>
            {locale === "zh" ? "EN" : "中文"}
          </button>
          <span style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>{user.display_name}</span>
          <button
            className="zf-btn"
            onClick={() => {
              clearStoredSession();
              setUser(null);
            }}
          >
            {dict.signOut}
          </button>
        </div>
      </header>

      <main style={{ padding: "1.15rem", maxWidth: 1440, width: "100%", margin: "0 auto" }}>
        {tab === "dashboard" && (
          <DashboardPage
            dict={dict}
            projects={projects}
            activeProjectId={activeProjectId}
            workflows={workflows}
            runs={runs}
            approvals={approvals}
            onOpenApprovals={() => setTab("approvals")}
            onOpenRun={(rid) => {
              setSelectedRunId(rid);
              setTab("runs");
            }}
            onRefresh={() => void refreshAll()}
          />
        )}
        {tab === "approvals" && (
          <ApprovalsPage
            dict={dict}
            approvals={approvals}
            onRefresh={() => void refreshAll()}
            onOpenRun={(rid) => {
              setSelectedRunId(rid);
              setTab("runs");
            }}
          />
        )}
        {tab === "studio" && (
          <StudioPage
            dict={dict}
            activeProjectId={activeProjectId}
            workflows={workflows}
            roles={roles}
            harnesses={harnesses}
            onRefresh={() => void refreshAll()}
            onRunStarted={(rid) => {
              setSelectedRunId(rid);
              setTab("runs");
              void refreshAll();
            }}
          />
        )}
        {tab === "runs" && (
          <RunInspectorPage
            dict={dict}
            runs={runs}
            selectedRunId={selectedRunId}
            onSelectRun={setSelectedRunId}
            onRefresh={() => void refreshAll()}
          />
        )}
        {tab === "admin" && (
          <CatalogVaultPage
            activeProjectId={activeProjectId}
            roles={roles}
            workflows={workflows}
            onRefresh={() => void refreshAll()}
          />
        )}
      </main>
    </div>
  );
}
