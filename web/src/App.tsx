import { useEffect, useState } from "react";
import { clearStoredSession, flowApi, getStoredToken } from "./api/client";
import { CommandPalette } from "./components/CommandPalette";
import { QuickAccessWizard } from "./components/QuickAccessWizard";
import { getDict, type Locale } from "./i18n/translations";
import { AccountGovernancePage } from "./pages/AccountGovernancePage";
import { ApprovalsPage } from "./pages/ApprovalsPage";
import { AuthPage } from "./pages/AuthPage";
import { CatalogVaultPage } from "./pages/CatalogVaultPage";
import { DashboardPage } from "./pages/DashboardPage";
import { IssuesPage } from "./pages/IssuesPage";
import { MarketsKnowledgePage } from "./pages/MarketsKnowledgePage";
import { OpsCenterPage } from "./pages/OpsCenterPage";
import { RunInspectorPage } from "./pages/RunInspectorPage";
import { SandboxesPage } from "./pages/SandboxesPage";
import { StudioPage } from "./pages/StudioPage";
import { WorkbenchPage } from "./pages/WorkbenchPage";
import type {
  AgentRoleRow,
  ApprovalRecord,
  HarnessDescriptor,
  ProjectRecord,
  RepositoryRecord,
  RunRecord,
  SandboxRecord,
  UserInfo,
  WorkflowRecord,
} from "./types/flow";

type TabKey =
  | "workbench"
  | "dashboard"
  | "issues"
  | "approvals"
  | "studio"
  | "sandboxes"
  | "runs"
  | "markets"
  | "ops"
  | "admin"
  | "account";

export function App() {
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [locale, setLocale] = useState<Locale>("zh");
  const [user, setUser] = useState<UserInfo | null>(null);
  const [authChecked, setAuthChecked] = useState(false);

  const [tab, setTab] = useState<TabKey>("workbench");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [wizardOpen, setWizardOpen] = useState(false);

  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null);
  const [workflows, setWorkflows] = useState<WorkflowRecord[]>([]);
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [roles, setRoles] = useState<AgentRoleRow[]>([]);
  const [harnesses, setHarnesses] = useState<HarnessDescriptor[]>([]);
  const [sandboxes, setSandboxes] = useState<SandboxRecord[]>([]);
  const [repositories, setRepositories] = useState<RepositoryRecord[]>([]);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);

  const dict = getDict(locale);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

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

      const [wfRes, rRes, roleRes, sbxRes, repoRes] = await Promise.all([
        flowApi.listWorkflows(effectivePid || undefined),
        flowApi.listRuns(effectivePid || undefined),
        flowApi.listRoles(effectivePid || undefined),
        flowApi.listSandboxes(effectivePid || undefined),
        effectivePid ? flowApi.listRepositories(effectivePid) : Promise.resolve({ items: [] }),
      ]);
      setWorkflows(wfRes.items);
      setRuns(rRes.items);
      setRoles(roleRes.items);
      setSandboxes(sbxRes.items);
      setRepositories(repoRes.items);
    } catch {
      // 认证失效时由 apiFetch 处理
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

  const railNav: Array<[TabKey, string, string]> = [
    ["workbench", "🤖", dict.navWorkbench],
    ["dashboard", "📊", dict.navDashboard],
    ["issues", "📋", dict.navIssues],
    ["approvals", "✅", `${dict.navApprovals} (${approvals.length})`],
    ["studio", "⚡", dict.navStudio],
    ["runs", "▶️", dict.navRuns],
    ["sandboxes", "📦", dict.navSandboxes],
    ["markets", "🧠", dict.navMarkets],
    ["ops", "🛰️", dict.navOps],
    ["admin", "🧩", dict.navAdmin],
    ["account", "🔐", dict.navAccount],
  ];

  return (
    <div style={{ minHeight: "100vh", display: "grid", gridTemplateColumns: "188px 1fr" }}>
      {/* 左侧主导航栏 */}
      <aside
        style={{
          borderRight: "1px solid var(--border-subtle)",
          background: "var(--bg-surface)",
          padding: "0.85rem 0.6rem",
          display: "flex",
          flexDirection: "column",
          gap: "0.3rem",
        }}
      >
        <div style={{ padding: "0.25rem 0.45rem 0.7rem", borderBottom: "1px solid var(--border-subtle)", marginBottom: "0.35rem" }}>
          <strong style={{ color: "var(--accent-amber)", fontSize: "1.05rem" }}>{dict.brand}</strong>
          <div style={{ fontSize: "0.7rem", color: "var(--text-muted)" }}>Task × Agent Studio</div>
        </div>
        {railNav.map(([k, icon, label]) => (
          <button
            key={k}
            className={`zf-btn ${tab === k ? "zf-btn-primary" : ""}`}
            style={{ justifyContent: "flex-start", display: "flex", gap: "0.45rem", width: "100%", textAlign: "left" }}
            onClick={() => setTab(k)}
          >
            <span>{icon}</span>
            <span style={{ fontSize: "0.83rem" }}>{label}</span>
          </button>
        ))}
        <div style={{ marginTop: "auto", paddingTop: "0.75rem", borderTop: "1px solid var(--border-subtle)", display: "grid", gap: "0.4rem" }}>
          <button className="zf-btn" style={{ width: "100%", fontSize: "0.78rem" }} onClick={() => setWizardOpen(true)}>
            🚀 快速接入向导
          </button>
          <button className="zf-btn" style={{ width: "100%", fontSize: "0.78rem" }} onClick={() => setPaletteOpen(true)}>
            ⌘K 命令面板
          </button>
        </div>
      </aside>

      {/* 右侧顶栏 + 主工作区 */}
      <div style={{ display: "grid", gridTemplateRows: "auto 1fr", minWidth: 0 }}>
        <header
          style={{
            borderBottom: "1px solid var(--border-subtle)",
            background: "var(--bg-surface)",
            padding: "0.55rem 1.15rem",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "0.65rem",
            flexWrap: "wrap",
          }}
        >
          <strong style={{ fontSize: "0.94rem" }}>
            {railNav.find(([k]) => k === tab)?.[2]}
          </strong>

          <div style={{ display: "flex", alignItems: "center", gap: "0.5rem" }}>
            <select
              className="zf-select"
              style={{ width: 175 }}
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

        <main style={{ padding: "1.05rem", maxWidth: 1480, width: "100%", margin: "0 auto", minWidth: 0 }}>
          {tab === "workbench" && (
            <WorkbenchPage
              activeProjectId={activeProjectId}
              workflows={workflows}
              roles={roles}
              repositories={repositories}
              onOpenRun={(rid) => {
                setSelectedRunId(rid);
                setTab("runs");
                void refreshAll();
              }}
            />
          )}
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
          {tab === "issues" && (
            <IssuesPage
              dict={dict}
              activeProjectId={activeProjectId}
              workflows={workflows}
              repositories={repositories}
              onOpenRun={(rid) => {
                setSelectedRunId(rid);
                setTab("runs");
                void refreshAll();
              }}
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
              sandboxes={sandboxes}
              repositories={repositories}
              onRefresh={() => void refreshAll()}
              onRunStarted={(rid) => {
                setSelectedRunId(rid);
                setTab("runs");
                void refreshAll();
              }}
            />
          )}
          {tab === "sandboxes" && (
            <SandboxesPage
              dict={dict}
              activeProjectId={activeProjectId}
              sandboxes={sandboxes}
              onRefresh={() => void refreshAll()}
              onOpenRun={(rid) => {
                setSelectedRunId(rid);
                setTab("runs");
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
          {tab === "markets" && (
            <MarketsKnowledgePage activeProjectId={activeProjectId} onRefresh={() => void refreshAll()} />
          )}
          {tab === "ops" && (
            <OpsCenterPage activeProjectId={activeProjectId} workflows={workflows} />
          )}
          {tab === "admin" && (
            <CatalogVaultPage
              activeProjectId={activeProjectId}
              roles={roles}
              workflows={workflows}
              repositories={repositories}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "account" && (
            <AccountGovernancePage
              activeProjectId={activeProjectId}
              projects={projects}
              onRefresh={() => void refreshAll()}
            />
          )}
        </main>
      </div>

      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        workflows={workflows}
        runs={runs}
        onNavigate={(next) => setTab(next as TabKey)}
        onOpenRun={(rid) => {
          setSelectedRunId(rid);
          setTab("runs");
        }}
        onOpenWizard={() => setWizardOpen(true)}
      />
      <QuickAccessWizard
        open={wizardOpen}
        onClose={() => setWizardOpen(false)}
        projects={projects}
        activeProjectId={activeProjectId}
        onSelectProject={setActiveProjectId}
        onNavigate={(next) => setTab(next as TabKey)}
      />
    </div>
  );
}
