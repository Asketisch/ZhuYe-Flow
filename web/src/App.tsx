import { useCallback, useEffect, useState } from "react";
import { clearStoredSession, flowApi } from "./api/client";
import { flowExtApi } from "./api/clientExt";
import type { SchemaCompatResp } from "./types/flowExt";
import { subscribeProjectEvents } from "./api/projectEvents";
import { CommandPalette } from "./components/CommandPalette";
import { NeedsYouTray } from "./components/NeedsYouTray";
import { QuickAccessWizard } from "./components/QuickAccessWizard";
import {
  IconAccount,
  IconApprovals,
  IconBot,
  IconCatalog,
  IconChevronDown,
  IconChevronRight,
  IconDashboard,
  IconIssues,
  IconMarkets,
  IconMoon,
  IconOps,
  IconProjects,
  IconRefresh,
  IconRuns,
  IconSandboxes,
  IconSearch,
  IconSparkles,
  IconStudio,
  IconSun,
} from "./components/ui/Icons";
import { useUiFeedback } from "./components/ui/ToastProvider";
import { getDict, type Locale } from "./i18n/translations";
import { AccountGovernancePage } from "./pages/AccountGovernancePage";
import { ApprovalsPage } from "./pages/ApprovalsPage";
import { AuthPage } from "./pages/AuthPage";
import { CatalogVaultPage } from "./pages/CatalogVaultPage";
import { DashboardPage } from "./pages/DashboardPage";
import { IssuesPage } from "./pages/IssuesPage";
import { MarketsKnowledgePage } from "./pages/MarketsKnowledgePage";
import { OpsCenterPage } from "./pages/OpsCenterPage";
import { ProjectsPage } from "./pages/ProjectsPage";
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
import { formatHashRoute, parseHashRoute, type TabKey } from "./utils/hashRoute";
import { isEditableTarget, resolveGoSequence } from "./utils/shortcutEngine";

export function App() {
  const ui = useUiFeedback();
  const initialRoute = typeof window !== "undefined" ? parseHashRoute(window.location.hash) : null;

  const [theme, setTheme] = useState<"dark" | "light">(() =>
    typeof localStorage !== "undefined" && localStorage.getItem("zf_theme") === "light" ? "light" : "dark",
  );
  const [locale, setLocale] = useState<Locale>(() =>
    typeof localStorage !== "undefined" && localStorage.getItem("zf_locale") === "en" ? "en" : "zh",
  );
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);

  const [user, setUser] = useState<UserInfo | null>(null);
  const [authChecked, setAuthChecked] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  const [tab, setTabState] = useState<TabKey>(initialRoute?.tab ?? "workbench");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [wizardOpen, setWizardOpen] = useState(false);

  const [projects, setProjects] = useState<ProjectRecord[]>([]);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(() =>
    typeof localStorage !== "undefined" ? localStorage.getItem("zf_active_project") : null,
  );
  const [workflows, setWorkflows] = useState<WorkflowRecord[]>([]);
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [approvals, setApprovals] = useState<ApprovalRecord[]>([]);
  const [roles, setRoles] = useState<AgentRoleRow[]>([]);
  const [harnesses, setHarnesses] = useState<HarnessDescriptor[]>([]);
  const [sandboxes, setSandboxes] = useState<SandboxRecord[]>([]);
  const [repositories, setRepositories] = useState<RepositoryRecord[]>([]);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(
    initialRoute?.tab === "runs" ? initialRoute.resourceId ?? null : null,
  );
  const [selectedWfId, setSelectedWfId] = useState<string | null>(
    initialRoute?.tab === "studio" ? initialRoute.resourceId ?? null : null,
  );
  const [selectedSandboxId, setSelectedSandboxId] = useState<string | null>(
    initialRoute?.tab === "sandboxes" ? initialRoute.resourceId ?? null : null,
  );
  const [importedToml, setImportedToml] = useState<{ nonce: number; toml: string } | null>(null);
  const [issuesInitialView, setIssuesInitialView] = useState<{
    mode: "list" | "kanban" | "triage" | "cycles";
    nonce: number;
  } | null>(null);
  const [accountInitialTab, setAccountInitialTab] = useState<{
    tab: "models" | "tokens" | "domains" | "security" | "users";
    executorId?: string | null;
    nonce: number;
  } | null>(null);
  const [projectEventSeq, setProjectEventSeq] = useState(0);
  const [schemaCompat, setSchemaCompat] = useState<SchemaCompatResp | null>(null);
  const [schemaBannerDismissed, setSchemaBannerDismissed] = useState(false);

  const dict = getDict(locale);

  const navigate = useCallback((nextTab: TabKey, resourceId?: string | null) => {
    setTabState(nextTab);
    if (nextTab === "runs" && resourceId !== undefined) {
      setSelectedRunId(resourceId);
    }
    if (nextTab === "studio" && resourceId !== undefined) {
      setSelectedWfId(resourceId);
    }
    if (nextTab === "sandboxes" && resourceId !== undefined) {
      setSelectedSandboxId(resourceId);
    }
    if (typeof window !== "undefined") {
      const target = formatHashRoute(nextTab, resourceId);
      if (window.location.hash !== target) {
        window.location.hash = target;
      }
    }
  }, []);

  useEffect(() => {
    const onHashChange = () => {
      const parsed = parseHashRoute(window.location.hash);
      if (parsed) {
        setTabState(parsed.tab);
        if (parsed.tab === "runs") {
          setSelectedRunId(parsed.resourceId ?? null);
        }
        if (parsed.tab === "studio") {
          setSelectedWfId(parsed.resourceId ?? null);
        }
        if (parsed.tab === "sandboxes") {
          setSelectedSandboxId(parsed.resourceId ?? null);
        }
      }
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("zf_theme", theme);
    }
  }, [theme]);

  useEffect(() => {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("zf_locale", locale);
    }
  }, [locale]);

  useEffect(() => {
    if (typeof localStorage !== "undefined" && activeProjectId) {
      localStorage.setItem("zf_active_project", activeProjectId);
    }
  }, [activeProjectId]);

  useEffect(() => {
    let pendingGoTimer: number | null = null;
    let awaitingGo = false;
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey || isEditableTarget(e.target)) return;
      const k = e.key.toLowerCase();
      if (awaitingGo) {
        awaitingGo = false;
        if (pendingGoTimer !== null) window.clearTimeout(pendingGoTimer);
        const dest = resolveGoSequence(k);
        if (dest) {
          e.preventDefault();
          if (dest === "triage") {
            setIssuesInitialView({ mode: "triage", nonce: Date.now() });
            navigate("issues");
          } else {
            navigate(dest);
          }
        }
        return;
      }
      if (k === "g") {
        awaitingGo = true;
        pendingGoTimer = window.setTimeout(() => {
          awaitingGo = false;
        }, 900);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (pendingGoTimer !== null) window.clearTimeout(pendingGoTimer);
    };
  }, [navigate]);

  useEffect(() => {
    if (!user || !activeProjectId) return;
    return subscribeProjectEvents(activeProjectId, () => {
      setProjectEventSeq((n) => n + 1);
    });
  }, [user, activeProjectId]);

  const refreshAll = useCallback(
    async (pid = activeProjectId) => {
      setRefreshing(true);
      try {
        const [pRes, appRes] = await Promise.all([
          flowApi.listProjects(),
          flowApi.listApprovals(true),
        ]);
        setProjects(pRes.items);
        setApprovals(appRes.items);

        const hasPid = pid && pRes.items.some((p) => p.id === pid);
        const effectivePid = hasPid ? pid : pRes.items[0]?.id || null;
        if (effectivePid !== pid) setActiveProjectId(effectivePid);

        const [hRes, wfRes, rRes, roleRes, sbxRes, repoRes] = await Promise.all([
          flowApi.listHarnesses(effectivePid || undefined),
          flowApi.listWorkflows(effectivePid || undefined),
          flowApi.listRuns(effectivePid || undefined),
          flowApi.listRoles(effectivePid || undefined),
          flowApi.listSandboxes(effectivePid || undefined),
          effectivePid ? flowApi.listRepositories(effectivePid) : Promise.resolve({ items: [] }),
        ]);
        setHarnesses(hRes.items);
        setWorkflows(wfRes.items);
        setRuns(rRes.items);
        setRoles(roleRes.items);
        setSandboxes(sbxRes.items);
        setRepositories(repoRes.items);
      } catch (err) {
        if (user) {
          ui.error(err instanceof Error ? err.message : String(err));
        }
      } finally {
        setRefreshing(false);
      }
    },
    [activeProjectId, ui, user],
  );

  useEffect(() => {
    flowApi
      .me()
      .then(async (u) => {
        setUser(u);
        try {
          const pref = await flowExtApi.getMyPreferences();
          if (pref.preferences?.theme === "light" || pref.preferences?.theme === "dark") {
            setTheme(pref.preferences.theme);
          }
          if (pref.preferences?.locale === "en" || pref.preferences?.locale === "zh") {
            setLocale(pref.preferences.locale);
          }
        } catch {
          // 忽略偏好读取异常，沿用本地配置
        }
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

  useEffect(() => {
    if (!user) return;
    let cancelled = false;
    void flowExtApi
      .getSchemaCompat()
      .then((res) => {
        if (!cancelled) setSchemaCompat(res);
      })
      .catch(() => {
        // 兼容探针异常时不阻塞正常界面初始化
      });
    return () => {
      cancelled = true;
    };
  }, [user]);

  // 后台轻轮询：保持审批角标与活跃运行状态实时可见
  useEffect(() => {
    if (!user) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      void flowApi.listApprovals(true).then((r) => setApprovals(r.items)).catch(() => {});
      void flowApi.listRuns(activeProjectId || undefined).then((r) => setRuns(r.items)).catch(() => {});
    }, 12000);
    return () => window.clearInterval(timer);
  }, [user, activeProjectId]);

  function toggleTheme() {
    const next = theme === "dark" ? "light" : "dark";
    setTheme(next);
    void flowExtApi.updateMyPreferences({ theme: next, locale }).catch(() => {});
  }

  function toggleLocale() {
    const next: Locale = locale === "zh" ? "en" : "zh";
    setLocale(next);
    void flowExtApi.updateMyPreferences({ theme, locale: next }).catch(() => {});
  }

  if (!authChecked) {
    return (
      <div style={{ minHeight: "100vh", display: "grid", placeItems: "center", color: "var(--text-muted)" }}>
        {dict.loading}
      </div>
    );
  }

  if (!user) {
    return (
      <AuthPage
        dict={dict}
        theme={theme}
        locale={locale}
        onToggleTheme={toggleTheme}
        onToggleLocale={toggleLocale}
        onAuthenticated={(u) => {
          setUser(u);
          void refreshAll();
        }}
      />
    );
  }

  const railDomains: Array<{
    key: string;
    label: string;
    items: Array<{ key: TabKey; icon: React.ReactNode; label: string; badge?: number }>;
  }> = [
    {
      key: "inbox",
      label: dict.domainInbox,
      items: [
        { key: "workbench", icon: <IconBot size={16} />, label: dict.navWorkbench },
        { key: "approvals", icon: <IconApprovals size={16} />, label: dict.navApprovals, badge: approvals.length },
      ],
    },
    {
      key: "work",
      label: dict.domainWork,
      items: [
        { key: "issues", icon: <IconIssues size={16} />, label: dict.navIssues },
        { key: "projects", icon: <IconProjects size={16} />, label: dict.navProjects },
        { key: "dashboard", icon: <IconDashboard size={16} />, label: dict.navDashboard },
      ],
    },
    {
      key: "build",
      label: dict.domainBuild,
      items: [
        { key: "studio", icon: <IconStudio size={16} />, label: dict.navStudio },
        { key: "runs", icon: <IconRuns size={16} />, label: dict.navRuns },
        { key: "sandboxes", icon: <IconSandboxes size={16} />, label: dict.navSandboxes },
      ],
    },
    {
      key: "assets",
      label: dict.domainAssets,
      items: [
        { key: "admin", icon: <IconCatalog size={16} />, label: dict.navAdmin },
        { key: "markets", icon: <IconMarkets size={16} />, label: dict.navMarkets },
      ],
    },
    {
      key: "system",
      label: dict.domainSystem,
      items: [
        { key: "ops", icon: <IconOps size={16} />, label: dict.navOps },
        { key: "account", icon: <IconAccount size={16} />, label: dict.navAccount },
      ],
    },
  ];
  const railNav = railDomains.flatMap((d) => d.items);

  const activeRuns = runs.filter((r) =>
    ["running", "queued", "waiting_approval", "waiting_input", "paused"].includes(r.status),
  );
  const currentTabMeta =
    railNav.find((n) => n.key === tab) ??
    (tab === "projects" ? { key: "projects" as TabKey, icon: <IconProjects size={16} />, label: dict.navProjects } : undefined);

  return (
    <div
      className="zf-shell-grid"
      style={{
        minHeight: "100vh",
        display: "grid",
        gridTemplateColumns: sidebarCollapsed ? "62px 1fr" : "212px 1fr",
      }}
    >
      {/* 左侧五域主导航栏 */}
      <aside
        style={{
          borderRight: "1px solid var(--border-alpha-md, var(--border-subtle))",
          background: "var(--bg-rail)",
          padding: "0.75rem 0.5rem",
          display: "flex",
          flexDirection: "column",
          gap: "0.28rem",
          minWidth: 0,
        }}
      >
        <div
          style={{
            padding: "0.2rem 0.4rem 0.65rem",
            borderBottom: "1px solid var(--border-subtle)",
            marginBottom: "0.3rem",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
          }}
        >
          {!sidebarCollapsed && (
            <div className="zf-hide-compact" style={{ minWidth: 0, display: "flex", alignItems: "center", gap: "0.48rem" }}>
              <span className="zf-brand-mark">Z</span>
              <div style={{ minWidth: 0 }}>
                <strong style={{ color: "var(--text-primary)", fontSize: "0.96rem", letterSpacing: "-0.015em" }}>{dict.brand}</strong>
                <div style={{ fontSize: "0.66rem", color: "var(--text-muted)" }}>Task × Agent Studio</div>
              </div>
            </div>
          )}
          <button
            className="zf-btn"
            style={{ padding: "0.22rem 0.4rem", background: "transparent", borderColor: "transparent" }}
            title="Collapse sidebar"
            onClick={() => setSidebarCollapsed((c) => !c)}
          >
            {sidebarCollapsed ? <IconChevronRight size={14} /> : <IconChevronDown size={14} />}
          </button>
        </div>

        {railDomains.map((domain, dIdx) => (
          <div key={domain.key} style={{ display: "grid", gap: "0.14rem", marginTop: dIdx > 0 ? "0.24rem" : 0 }}>
            {!sidebarCollapsed && (
              <div
                className="zf-hide-compact"
                style={{
                  fontSize: "0.64rem",
                  fontWeight: 600,
                  letterSpacing: "0.04em",
                  color: "var(--text-muted)",
                  padding: "0.12rem 0.55rem",
                  textTransform: "uppercase",
                }}
              >
                {domain.label}
              </div>
            )}
            {domain.items.map((item) => (
              <button
                key={item.key}
                className={`zf-nav-item ${tab === item.key ? "is-active" : ""}`}
                style={{
                  justifyContent: sidebarCollapsed ? "center" : "space-between",
                  gap: "0.45rem",
                  textAlign: "left",
                  padding: sidebarCollapsed ? "0.44rem" : "0.38rem 0.65rem",
                }}
                title={item.label}
                onClick={() => navigate(item.key)}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: "0.5rem", minWidth: 0 }}>
                  {item.icon}
                  {!sidebarCollapsed && (
                    <span className="zf-hide-compact" style={{ fontSize: "0.82rem", overflow: "hidden", textOverflow: "ellipsis" }}>
                      {item.label}
                    </span>
                  )}
                </span>
                {!sidebarCollapsed && typeof item.badge === "number" && item.badge > 0 && (
                  <span
                    className="zf-badge zf-hide-compact"
                    style={{
                      background: "var(--status-warning-soft)",
                      color: "var(--status-warning)",
                      borderColor: "var(--status-warning)",
                      padding: "0 0.4rem",
                      fontSize: "0.68rem",
                    }}
                  >
                    {item.badge}
                  </span>
                )}
              </button>
            ))}
          </div>
        ))}

        {/* 实时运行中任务快速切换区 */}
        {!sidebarCollapsed && activeRuns.length > 0 && (
          <div
            className="zf-hide-compact"
            style={{
              marginTop: "0.45rem",
              paddingTop: "0.55rem",
              borderTop: "1px solid var(--border-subtle)",
              display: "grid",
              gap: "0.25rem",
            }}
          >
            <div style={{ fontSize: "0.7rem", color: "var(--text-muted)", padding: "0 0.3rem", fontWeight: 600 }}>
              LIVE ({activeRuns.length})
            </div>
            {activeRuns.slice(0, 4).map((r) => (
              <button
                key={r.id}
                className="zf-btn"
                style={{
                  justifyContent: "space-between",
                  padding: "0.28rem 0.45rem",
                  fontSize: "0.74rem",
                  background: "var(--bg-surface)",
                }}
                onClick={() => navigate("runs", r.id)}
              >
                <span style={{ fontFamily: "var(--font-mono)" }}>#{r.id.slice(0, 6)}</span>
                <span style={{ color: r.status === "waiting_approval" ? "var(--status-warning)" : "var(--status-running)" }}>
                  {r.status}
                </span>
              </button>
            ))}
          </div>
        )}

        <div
          style={{
            marginTop: "auto",
            paddingTop: "0.65rem",
            borderTop: "1px solid var(--border-subtle)",
            display: "grid",
            gap: "0.38rem",
          }}
        >
          <button
            className="zf-btn"
            style={{ width: "100%", fontSize: "0.78rem", justifyContent: sidebarCollapsed ? "center" : "flex-start" }}
            title={dict.quickWizard}
            onClick={() => setWizardOpen(true)}
          >
            <IconSparkles size={14} />
            {!sidebarCollapsed && <span className="zf-hide-compact">{dict.quickWizard}</span>}
          </button>
          <button
            className="zf-btn"
            style={{ width: "100%", fontSize: "0.78rem", justifyContent: sidebarCollapsed ? "center" : "flex-start" }}
            title={dict.commandPalette}
            onClick={() => setPaletteOpen(true)}
          >
            <IconSearch size={14} />
            {!sidebarCollapsed && <span className="zf-hide-compact">⌘K {dict.commandPalette}</span>}
          </button>
        </div>
      </aside>

      {/* 右侧顶栏 + 主工作区 */}
      <div style={{ display: "grid", gridTemplateRows: "auto 1fr", minWidth: 0, background: "var(--bg-canvas)" }}>
        <header
          style={{
            borderBottom: "1px solid var(--border-subtle)",
            background: "var(--bg-header)",
            padding: "0.52rem 1.1rem",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "0.65rem",
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "0.5rem" }}>
            {currentTabMeta?.icon}
            <strong style={{ fontSize: "0.94rem" }}>{currentTabMeta?.label}</strong>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: "0.45rem", flexWrap: "wrap" }}>
            <NeedsYouTray
              dict={dict}
              approvals={approvals}
              runs={runs}
              onOpenApprovals={() => navigate("approvals")}
              onOpenRun={(rid) => navigate("runs", rid)}
              onRefresh={() => void refreshAll()}
            />
            <select
              className="zf-select"
              style={{ width: 180 }}
              value={activeProjectId || ""}
              onChange={(e) => setActiveProjectId(e.target.value || null)}
            >
              <option value="">{dict.projectLabel}</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
            <button
              className="zf-btn"
              onClick={() => void refreshAll()}
              disabled={refreshing}
              title={dict.refresh}
            >
              <IconRefresh size={14} />
              <span className="zf-hide-compact">{refreshing ? dict.loading : dict.refresh}</span>
            </button>
            <button className="zf-btn" onClick={toggleTheme} title={dict.themeToggle}>
              {theme === "dark" ? <IconSun size={14} /> : <IconMoon size={14} />}
              <span>{theme === "dark" ? "Light" : "Dark"}</span>
            </button>
            <button className="zf-btn" onClick={toggleLocale}>
              {locale === "zh" ? "EN" : "中文"}
            </button>
            <span style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>{user.display_name}</span>
            <button
              className="zf-btn"
              onClick={() => {
                void flowApi.logout().finally(() => setUser(null));
              }}
            >
              {dict.signOut}
            </button>
          </div>
        </header>

        <main style={{ padding: "1.05rem", maxWidth: 1520, width: "100%", margin: "0 auto", minWidth: 0 }}>
          {schemaCompat?.safe_mode_required && !schemaBannerDismissed && (
            <div
              className="zf-card"
              role="alert"
              style={{
                marginBottom: "0.9rem",
                borderColor: "var(--status-failed)",
                background: "var(--bg-subtle)",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: "0.75rem",
                flexWrap: "wrap",
              }}
            >
              <div style={{ fontSize: "0.82rem", display: "grid", gap: 4 }}>
                <strong style={{ color: "var(--status-failed)" }}>{dict.schemaSafeModeTitle}</strong>
                <span style={{ color: "var(--text-muted)" }}>
                  {dict.schemaSafeModeDesc}{" "}
                  <code style={{ fontFamily: "var(--font-mono)" }}>
                    {(schemaCompat.report?.unknown_future_versions ?? []).join(", ") || "unknown"}
                  </code>
                </span>
              </div>
              <button className="zf-btn" onClick={() => setSchemaBannerDismissed(true)}>
                {dict.schemaDismiss}
              </button>
            </div>
          )}
          {tab === "workbench" && (
            <WorkbenchPage
              dict={dict}
              activeProjectId={activeProjectId}
              workflows={workflows}
              roles={roles}
              repositories={repositories}
              onOpenRun={(rid) => {
                navigate("runs", rid);
                void refreshAll();
              }}
              onOpenModelSettings={(executorId) => {
                setAccountInitialTab({ tab: "models", executorId, nonce: Date.now() });
                navigate("account");
              }}
              onImportWorkflowToml={(toml) => {
                setImportedToml({ nonce: Date.now(), toml });
                navigate("studio");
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
              onOpenApprovals={() => navigate("approvals")}
              onOpenRun={(rid) => navigate("runs", rid)}
              onOpenWorkflow={(wfId) => navigate("studio", wfId)}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "projects" && (
            <ProjectsPage
              dict={dict}
              activeProjectId={activeProjectId}
              onSelectProject={setActiveProjectId}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "issues" && (
            <IssuesPage
              dict={dict}
              activeProjectId={activeProjectId}
              workflows={workflows}
              repositories={repositories}
              initialViewMode={issuesInitialView}
              projectEventSeq={projectEventSeq}
              onOpenRun={(rid) => {
                navigate("runs", rid);
                void refreshAll();
              }}
            />
          )}
          {tab === "approvals" && (
            <ApprovalsPage
              dict={dict}
              approvals={approvals}
              onRefresh={() => void refreshAll()}
              onOpenRun={(rid) => navigate("runs", rid)}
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
              initialWorkflowId={selectedWfId}
              importedToml={importedToml}
              onRefresh={() => void refreshAll()}
              onRunStarted={(rid) => {
                navigate("runs", rid);
                void refreshAll();
              }}
              onOpenModelSettings={(executorId) => {
                setAccountInitialTab({ tab: "models", executorId, nonce: Date.now() });
                navigate("account");
              }}
            />
          )}
          {tab === "sandboxes" && (
            <SandboxesPage
              dict={dict}
              activeProjectId={activeProjectId}
              sandboxes={sandboxes}
              initialSandboxId={selectedSandboxId}
              onRefresh={() => void refreshAll()}
              onOpenRun={(rid) => navigate("runs", rid)}
            />
          )}
          {tab === "runs" && (
            <RunInspectorPage
              dict={dict}
              runs={runs}
              selectedRunId={selectedRunId}
              onSelectRun={(rid) => {
                setSelectedRunId(rid);
                if (rid && typeof window !== "undefined") {
                  window.location.hash = formatHashRoute("runs", rid);
                }
              }}
              onOpenSandbox={(sid) => navigate("sandboxes", sid)}
              onNavigateTab={(next) => navigate(next as TabKey)}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "markets" && (
            <MarketsKnowledgePage
              dict={dict}
              activeProjectId={activeProjectId}
              onOpenRun={(rid) => navigate("runs", rid)}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "ops" && (
            <OpsCenterPage dict={dict} activeProjectId={activeProjectId} workflows={workflows} />
          )}
          {tab === "admin" && (
            <CatalogVaultPage
              activeProjectId={activeProjectId}
              roles={roles}
              workflows={workflows}
              repositories={repositories}
              onOpenModelSettings={(executorId) => {
                setAccountInitialTab({ tab: "models", executorId: executorId ?? null, nonce: Date.now() });
                navigate("account");
              }}
              onRefresh={() => void refreshAll()}
            />
          )}
          {tab === "account" && (
            <AccountGovernancePage
              dict={dict}
              isAdmin={user.platform_role === "admin" || user.platform_role === "platform_admin"}
              activeProjectId={activeProjectId}
              projects={projects}
              initialTab={accountInitialTab}
              onRefresh={() => void refreshAll()}
            />
          )}
        </main>
      </div>

      <CommandPalette
        open={paletteOpen}
        locale={locale}
        onClose={() => setPaletteOpen(false)}
        workflows={workflows}
        runs={runs}
        approvals={approvals}
        roles={roles}
        sandboxes={sandboxes}
        onNavigate={(next) => navigate(next as TabKey)}
        onOpenWorkflow={(wfId) => navigate("studio", wfId)}
        onOpenRun={(rid) => navigate("runs", rid)}
        onOpenWizard={() => setWizardOpen(true)}
      />
      <QuickAccessWizard
        open={wizardOpen}
        locale={locale}
        onClose={() => setWizardOpen(false)}
        projects={projects}
        activeProjectId={activeProjectId}
        onSelectProject={setActiveProjectId}
        onNavigate={(next) => navigate(next as TabKey)}
        onRefreshProjects={() => refreshAll()}
      />
    </div>
  );
}
