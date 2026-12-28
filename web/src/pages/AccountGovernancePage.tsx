import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { ExecutorModelConfigPanel } from "../components/settings/ExecutorModelConfigPanel";
import { IconCheck, IconCopy, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { ProjectRecord } from "../types/flow";
import type {
  ApiTokenItem,
  BusinessDomainItem,
  DomainAssignmentItem,
  ExecutorCatalogItem,
  HostTrustItem,
  PlatformUserItem,
  ProjectJoinRequestItem,
  UserGitCredItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  isAdmin: boolean;
  activeProjectId: string | null;
  projects: ProjectRecord[];
  initialTab?: { tab: "models" | "tokens" | "domains" | "security" | "users"; executorId?: string | null; nonce: number } | null;
  onRefresh: () => void;
}

export function AccountGovernancePage({ dict, isAdmin, activeProjectId, projects, initialTab, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [tab, setTab] = useState<"models" | "tokens" | "domains" | "security" | "users">(initialTab?.tab ?? "models");
  const [focusExecutorId, setFocusExecutorId] = useState<string | null>(initialTab?.executorId ?? null);
  const [tokens, setTokens] = useState<ApiTokenItem[]>([]);
  const [revealedTok, setRevealedTok] = useState<string | null>(null);
  const [gitCreds, setGitCreds] = useState<UserGitCredItem[]>([]);
  const [domains, setDomains] = useState<BusinessDomainItem[]>([]);
  const [allProjectsIncArchived, setAllProjectsIncArchived] = useState<ProjectRecord[]>(projects);
  const [domainAssignments, setDomainAssignments] = useState<DomainAssignmentItem[]>([]);
  const [domainReport, setDomainReport] = useState<Array<Record<string, unknown>>>([]);
  const [joinReqs, setJoinReqs] = useState<ProjectJoinRequestItem[]>([]);
  const [hosts, setHosts] = useState<HostTrustItem[]>([]);
  const [platformUsers, setPlatformUsers] = useState<PlatformUserItem[]>([]);
  const [executors, setExecutors] = useState<ExecutorCatalogItem[]>([]);

  // 偏好设置
  const [prefExecutor, setPrefExecutor] = useState("zhuye");
  const [prefModel, setPrefModel] = useState("default");
  const [prefEffort, setPrefEffort] = useState("medium");

  // Token & Git & GitHub
  const [tokName, setTokName] = useState("");
  const [ghToken, setGhToken] = useState("");
  const [ghUser, setGhUser] = useState("");
  const [gitKind, setGitKind] = useState<"http_token" | "ssh_key">("http_token");
  const [gitLabel, setGitLabel] = useState("");
  const [gitHost, setGitHost] = useState("github.com");
  const [gitUser, setGitUser] = useState("git");
  const [gitPubKey, setGitPubKey] = useState("");
  const [gitSecret, setGitSecret] = useState("");

  // Domains
  const [domSlug, setDomSlug] = useState("");
  const [domName, setDomName] = useState("");

  // Host Trust
  const [hostKind, setHostKind] = useState<"ssh" | "https">("ssh");
  const [hostVal, setHostVal] = useState("");
  const [hostPort, setHostPort] = useState("22");
  const [hostFingerprint, setHostFingerprint] = useState("");

  // Password Reset
  const [resetPassMap, setResetPassMap] = useState<Record<string, string>>({});

  const originUrl =
    typeof window !== "undefined" && window.location?.origin
      ? window.location.origin
      : "http://localhost:8090";

  async function loadAll() {
    try {
      const [tRes, gRes, dRes, hRes, archRes, drRes, exRes] = await Promise.all([
        flowExtApi.listApiTokens(),
        flowExtApi.listMyGitCreds(),
        flowExtApi.listBusinessDomains(),
        flowExtApi.listHostTrust().catch(() => ({ items: [] })),
        flowApi.listProjects({ include_archived: true }).catch(() => ({ items: projects })),
        flowExtApi.getDomainReport(30).catch(() => ({ items: [] })),
        flowExtApi.listExecutorModels(activeProjectId || undefined).catch(() => ({ items: [] })),
      ]);
      setTokens(tRes.items);
      setGitCreds(gRes.items);
      setDomains(dRes.items);
      setHosts(hRes.items);
      setAllProjectsIncArchived(archRes.items);
      setDomainReport(drRes.items || []);
      setExecutors(exRes.items || []);

      void flowExtApi.getMyPreferences().then((p) => {
        if (typeof p.preferences?.default_executor === "string") setPrefExecutor(p.preferences.default_executor);
        if (typeof p.preferences?.default_model === "string") setPrefModel(p.preferences.default_model);
        if (typeof p.preferences?.default_effort === "string") setPrefEffort(p.preferences.default_effort);
      }).catch(() => {});

      void flowExtApi.listPlatformUsers().then((r) => setPlatformUsers(r.items)).catch(() => {});

      if (activeProjectId) {
        const [jr, da] = await Promise.all([
          flowExtApi.listJoinRequests(activeProjectId).catch(() => ({ items: [] })),
          flowExtApi.listDomainAssignments(activeProjectId).catch(() => ({ items: [] })),
        ]);
        setJoinReqs(jr.items);
        setDomainAssignments(da.items);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  useEffect(() => {
    if (initialTab?.tab) {
      setTab(initialTab.tab);
      if (initialTab.executorId !== undefined) {
        setFocusExecutorId(initialTab.executorId ?? null);
      }
    }
  }, [initialTab?.nonce]);

  const mcpPromptSnippet = JSON.stringify(
    {
      mcpServers: {
        "zhuye-flow": {
          command: "zhuye-flow",
          args: ["mcp"],
          env: {
            ZHUYE_FLOW_URL: originUrl,
            ZHUYE_FLOW_TOKEN: revealedTok || "<zf_pat_your_token_here>",
          },
        },
      },
    },
    null,
    2,
  );

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
        <button className={`zf-btn ${tab === "models" ? "zf-btn-primary" : ""}`} onClick={() => setTab("models")}>
          {dict.modelCfgTabTitle}
        </button>
        <button className={`zf-btn ${tab === "tokens" ? "zf-btn-primary" : ""}`} onClick={() => setTab("tokens")}>
          API 密钥 · MCP 接入 · 个人 Git
        </button>
        <button className={`zf-btn ${tab === "domains" ? "zf-btn-primary" : ""}`} onClick={() => setTab("domains")}>
          业务域与归档恢复 ({domains.length})
        </button>
        <button className={`zf-btn ${tab === "security" ? "zf-btn-primary" : ""}`} onClick={() => setTab("security")}>
          个人偏好 · 入组审批 · 受信任主机
        </button>
        {platformUsers.length > 0 && (
          <button className={`zf-btn ${tab === "users" ? "zf-btn-primary" : ""}`} onClick={() => setTab("users")}>
            平台用户管理 ({platformUsers.length})
          </button>
        )}
      </div>

      {/* 0. AGENT MODELS & ENDPOINTS */}
      {tab === "models" && (
        <ExecutorModelConfigPanel
          dict={dict}
          activeProjectId={activeProjectId}
          isAdmin={isAdmin}
          executors={executors}
          focusExecutorId={focusExecutorId}
          onChanged={() => {
            void loadAll();
            onRefresh();
          }}
        />
      )}

      {/* 1. TOKENS + MCP SETUP + GIT */}
      {tab === "tokens" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.6rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>Personal API Tokens (zf_pat_*)</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="密钥备注名..." value={tokName} onChange={(e) => setTokName(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  tokName.trim() &&
                  void flowExtApi
                    .createApiToken(tokName.trim())
                    .then((res) => {
                      setTokName("");
                      setRevealedTok(res.token);
                      ui.success("已签发 PAT 访问密钥");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                生成密钥
              </button>
            </div>
            {revealedTok && (
              <div style={{ padding: "0.55rem", background: "var(--accent-amber-soft)", border: "1px solid var(--accent-amber)", borderRadius: 6, fontSize: "0.78rem", wordBreak: "break-all" }}>
                <strong>明文密钥：</strong> <code>{revealedTok}</code>
              </div>
            )}
            {tokens.map((t) => (
              <div key={t.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                <span><strong>{t.name}</strong> <code>{t.token_prefix}...</code> {t.revoked_at && "(已吊销)"}</span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    onClick={() =>
                      void flowExtApi
                        .revealApiToken(t.id)
                        .then((r) => setRevealedTok(r.token))
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    揭示
                  </button>
                  <button
                    className="zf-btn zf-btn-danger"
                    onClick={() =>
                      void flowExtApi.revokeApiToken(t.id).then(loadAll).then(() => ui.info("Token 已吊销")).catch((e) => ui.error(String(e)))
                    }
                  >
                    吊销
                  </button>
                </div>
              </div>
            ))}

            <div style={{ marginTop: 8, paddingTop: 8, borderTop: "1px solid var(--border-subtle)", display: "grid", gap: 6 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong style={{ fontSize: "0.84rem" }}>MCP 客户端一键配置 (Claude Code / Cursor / Codex)</strong>
                <button
                  className="zf-btn"
                  style={{ padding: "0.18rem 0.5rem", fontSize: 11 }}
                  onClick={() => {
                    navigator.clipboard?.writeText(mcpPromptSnippet).catch(() => {});
                    ui.success("已复制 MCP 配置 JSON");
                  }}
                >
                  <IconCopy size={12} /> 复制 JSON
                </button>
              </div>
              <pre style={{ margin: 0, padding: 8, borderRadius: 6, background: "var(--bg-subtle)", fontSize: "0.74rem", fontFamily: "var(--font-mono)", overflowX: "auto" }}>
                {mcpPromptSnippet}
              </pre>
            </div>
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.6rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>GitHub OAuth / PAT 与个人 Git SSH/HTTP 凭据</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="GitHub 用户名" value={ghUser} onChange={(e) => setGhUser(e.target.value)} />
              <input className="zf-input" type="password" placeholder="ghp_..." value={ghToken} onChange={(e) => setGhToken(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  ghToken.trim() &&
                  void flowExtApi
                    .connectGithub(ghToken.trim(), ghUser.trim())
                    .then(() => {
                      setGhToken("");
                      ui.success("GitHub 凭据已连接");
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                连接
              </button>
              <button
                className="zf-btn zf-btn-danger"
                onClick={() =>
                  void flowExtApi.disconnectGithub().then(() => ui.info("已断开 GitHub 连接")).catch((e) => ui.error(String(e)))
                }
              >
                断开
              </button>
            </div>

            <div style={{ display: "grid", gridTemplateColumns: "120px 1fr 1fr", gap: 6, marginTop: 4 }}>
              <select className="zf-select" value={gitKind} onChange={(e) => setGitKind(e.target.value as typeof gitKind)}>
                <option value="http_token">HTTP Token</option>
                <option value="ssh_key">SSH Private Key</option>
              </select>
              <input className="zf-input" placeholder="凭据备注名" value={gitLabel} onChange={(e) => setGitLabel(e.target.value)} />
              <input className="zf-input" placeholder="Host (github.com)" value={gitHost} onChange={(e) => setGitHost(e.target.value)} />
            </div>
            {gitKind === "ssh_key" && (
              <div style={{ display: "grid", gridTemplateColumns: "120px 1fr", gap: 6 }}>
                <input className="zf-input" placeholder="用户名 (git)" value={gitUser} onChange={(e) => setGitUser(e.target.value)} />
                <input className="zf-input" placeholder="可选：SSH 公钥 (ssh-ed25519 ...)" value={gitPubKey} onChange={(e) => setGitPubKey(e.target.value)} />
              </div>
            )}
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" type="password" placeholder={gitKind === "ssh_key" ? "SSH 私钥 PEM 明文..." : "HTTP Personal Access Token..."} value={gitSecret} onChange={(e) => setGitSecret(e.target.value)} />
              <button
                className="zf-btn"
                onClick={() =>
                  gitLabel.trim() &&
                  gitSecret.trim() &&
                  void flowExtApi
                    .addMyGitCred({
                      kind: gitKind,
                      label: gitLabel.trim(),
                      host: gitHost.trim() || "*",
                      username: gitUser.trim() || "git",
                      public_key: gitPubKey.trim() || undefined,
                      secret: gitSecret,
                    })
                    .then(() => {
                      setGitLabel("");
                      setGitSecret("");
                      setGitPubKey("");
                      ui.success("个人 Git 凭据已添加");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                添加凭据
              </button>
            </div>
            {gitCreds.map((g) => (
              <div key={g.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                <span><strong>{g.label}</strong> ({g.kind} @ {g.host})</span>
                <button className="zf-btn zf-btn-danger" onClick={() => void flowExtApi.deleteMyGitCred(g.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                  <IconTrash size={12} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* 2. DOMAINS + ARCHIVE/RESTORE */}
      {tab === "domains" && (
        <div style={{ display: "grid", gap: "0.9rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
              <h4 style={{ margin: 0 }}>业务域组织治理 ({domains.length})</h4>
              <div style={{ display: "flex", gap: "0.4rem" }}>
                <input className="zf-input" placeholder="slug (如 payment)" value={domSlug} onChange={(e) => setDomSlug(e.target.value)} />
                <input className="zf-input" placeholder="名称 (如 核心支付域)" value={domName} onChange={(e) => setDomName(e.target.value)} />
                <button
                  className="zf-btn zf-btn-primary"
                  onClick={() =>
                    domSlug.trim() &&
                    domName.trim() &&
                    void flowExtApi
                      .createBusinessDomain({ slug: domSlug.trim(), name: domName.trim() })
                      .then(() => {
                        setDomSlug("");
                        setDomName("");
                        ui.success("业务域已创建");
                        return loadAll();
                      })
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  创建
                </button>
              </div>
              {domains.map((d) => (
                <div key={d.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                  <span><strong>{d.name}</strong> ({d.slug})</span>
                  <div style={{ display: "flex", gap: 4 }}>
                    {activeProjectId && (
                      <button
                        className="zf-btn"
                        onClick={() =>
                          void flowExtApi
                            .assignProjectDomain(activeProjectId, d.id, "UI 指派")
                            .then(() => {
                              ui.success(`已将当前项目划归「${d.name}」`);
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        划归当前项目
                      </button>
                    )}
                    <button className="zf-btn zf-btn-danger" onClick={() => void flowExtApi.deleteBusinessDomain(d.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                      <IconTrash size={12} />
                    </button>
                  </div>
                </div>
              ))}
              {domainAssignments.length > 0 && (
                <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", marginTop: 6 }}>
                  当前项目归属变更记录 ({domainAssignments.length}):{" "}
                  {domainAssignments.slice(0, 3).map((a) => new Date(a.created_at).toLocaleDateString()).join(", ")}
                </div>
              )}
            </div>

            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
              <h4 style={{ margin: 0 }}>项目归档与一键恢复（含已归档项目）</h4>
              {allProjectsIncArchived.map((p) => (
                <div key={p.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                  <span>
                    <strong>{p.name}</strong> ({p.slug}){" "}
                    {p.archived_at && <span className="zf-badge" style={{ color: "var(--status-danger)" }}>已归档</span>}
                  </span>
                  <div style={{ display: "flex", gap: 4 }}>
                    {p.archived_at ? (
                      <button
                        className="zf-btn zf-btn-primary"
                        onClick={() =>
                          void flowExtApi
                            .restoreProject(p.id)
                            .then(() => {
                              ui.success(`已恢复项目「${p.name}」`);
                              onRefresh();
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        恢复
                      </button>
                    ) : (
                      <button
                        className="zf-btn zf-btn-danger"
                        onClick={() =>
                          void flowExtApi
                            .archiveProject(p.id)
                            .then(() => {
                              ui.info(`已归档项目「${p.name}」`);
                              onRefresh();
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        归档
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </div>

          {domainReport.length > 0 && (
            <div className="zf-card">
              <strong style={{ fontSize: "0.88rem" }}>近 30 日跨业务域交付报告</strong>
              <pre style={{ margin: "6px 0 0", fontSize: "0.76rem", maxHeight: 160, overflow: "auto", background: "var(--bg-subtle)", padding: 8, borderRadius: 6 }}>
                {JSON.stringify(domainReport, null, 2)}
              </pre>
            </div>
          )}
        </div>
      )}

      {/* 3. PREFERENCES + JOIN REQUESTS + HOST TRUST */}
      {tab === "security" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: "0.9rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>个人默认执行器偏好</h4>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>默认 Harness</span>
              {executors.length > 0 ? (
                <select className="zf-select" value={prefExecutor} onChange={(e) => setPrefExecutor(e.target.value)}>
                  {!executors.some((ex) => ex.id === prefExecutor) && (
                    <option value={prefExecutor}>{prefExecutor}</option>
                  )}
                  {executors.map((ex) => (
                    <option key={ex.id} value={ex.id}>
                      {ex.display_name} ({ex.id}){ex.configured ? " ✓" : ""}
                    </option>
                  ))}
                </select>
              ) : (
                <input className="zf-input" value={prefExecutor} onChange={(e) => setPrefExecutor(e.target.value)} />
              )}
            </label>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>默认模型 Model</span>
              <input
                className="zf-input"
                list="account-pref-models"
                value={prefModel}
                onChange={(e) => setPrefModel(e.target.value)}
              />
              <datalist id="account-pref-models">
                {(executors.find((ex) => ex.id === prefExecutor)?.models ?? []).map((m) => (
                  <option key={m.id} value={m.id}>{m.label}</option>
                ))}
              </datalist>
            </label>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>默认推理深度 Effort</span>
              <select className="zf-select" value={prefEffort} onChange={(e) => setPrefEffort(e.target.value)}>
                <option value="low">low</option>
                <option value="medium">medium</option>
                <option value="high">high</option>
                <option value="max">max</option>
              </select>
            </label>
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                void flowExtApi
                  .updateMyPreferences({ default_executor: prefExecutor, default_model: prefModel, default_effort: prefEffort })
                  .then(() => ui.success("个人偏好已保存"))
                  .catch((e) => ui.error(String(e)))
              }
            >
              <IconCheck size={13} /> 保存偏好
            </button>
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>项目入组申请审批 ({joinReqs.length})</h4>
            {joinReqs.length === 0 && <span style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>当前无待审批申请</span>}
            {joinReqs.map((j) => (
              <div key={j.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                <span>{j.requester_user_id.slice(0, 8)} · {j.requested_role} · <span className="zf-badge">{j.status}</span></span>
                {j.status === "pending" && (
                  <div style={{ display: "flex", gap: 4 }}>
                    <button className="zf-btn zf-btn-primary" style={{ padding: "0.15rem 0.4rem", fontSize: 11 }} onClick={() => void flowExtApi.decideJoinRequest(j.id, true).then(loadAll).catch((e) => ui.error(String(e)))}>同意</button>
                    <button className="zf-btn zf-btn-danger" style={{ padding: "0.15rem 0.4rem", fontSize: 11 }} onClick={() => void flowExtApi.decideJoinRequest(j.id, false).then(loadAll).catch((e) => ui.error(String(e)))}>拒绝</button>
                    <button className="zf-btn" style={{ padding: "0.15rem 0.4rem", fontSize: 11 }} onClick={() => void flowExtApi.withdrawJoinRequest(j.id).then(loadAll).catch((e) => ui.error(String(e)))}>撤回</button>
                  </div>
                )}
              </div>
            ))}
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>受信任 SSH / HTTPS 主机 ({hosts.length})</h4>
            <div style={{ display: "grid", gridTemplateColumns: "95px 1fr 75px", gap: 4 }}>
              <select className="zf-select" value={hostKind} onChange={(e) => { setHostKind(e.target.value as typeof hostKind); setHostPort(e.target.value === "ssh" ? "22" : "443"); }}>
                <option value="ssh">SSH</option>
                <option value="https">HTTPS</option>
              </select>
              <input className="zf-input" placeholder="主机域名..." value={hostVal} onChange={(e) => setHostVal(e.target.value)} />
              <input className="zf-input" type="number" value={hostPort} onChange={(e) => setHostPort(e.target.value)} />
            </div>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="指纹 SHA256:... (可选)" value={hostFingerprint} onChange={(e) => setHostFingerprint(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  hostVal.trim() &&
                  void flowExtApi
                    .saveHostTrust({
                      kind: hostKind,
                      host: hostVal.trim(),
                      port: Number(hostPort) || (hostKind === "ssh" ? 22 : 443),
                      fingerprint: hostFingerprint.trim() || undefined,
                    })
                    .then(() => {
                      setHostVal("");
                      setHostFingerprint("");
                      ui.success("主机信任已记录");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                添加
              </button>
            </div>
            {hosts.map((h) => (
              <div key={h.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                <span><strong>{h.host}:{h.port}</strong> ({h.kind})</span>
                <button className="zf-btn zf-btn-danger" onClick={() => void flowExtApi.deleteHostTrust(h.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                  <IconTrash size={12} />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* 4. ADMIN USERS DIRECTORY */}
      {tab === "users" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <h4 style={{ margin: 0 }}>平台账号生命周期管理</h4>
          <table className="zf-table">
            <thead>
              <tr>
                <th>用户</th>
                <th>邮箱</th>
                <th>平台角色</th>
                <th>状态</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              {platformUsers.map((u) => (
                <tr key={u.id}>
                  <td><strong>{u.display_name}</strong></td>
                  <td>{u.email}</td>
                  <td><span className="zf-badge">{u.platform_role}</span></td>
                  <td><span className="zf-badge">{u.is_active ? "正常" : "已禁用"}</span></td>
                  <td>
                    <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                      <button
                        className={`zf-btn ${u.is_active ? "zf-btn-danger" : "zf-btn-primary"}`}
                        style={{ padding: "0.2rem 0.5rem", fontSize: "0.75rem" }}
                        onClick={() =>
                          void (u.is_active ? flowExtApi.disableAccount(u.id) : flowExtApi.enableAccount(u.id))
                            .then(loadAll)
                            .then(() => ui.success("账号状态已变更"))
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        {u.is_active ? "禁用" : "启用"}
                      </button>
                      <input
                        className="zf-input"
                        type="password"
                        style={{ width: 130, fontSize: "0.75rem", padding: "0.2rem 0.45rem" }}
                        placeholder="重置新密码..."
                        value={resetPassMap[u.id] || ""}
                        onChange={(e) => setResetPassMap((m) => ({ ...m, [u.id]: e.target.value }))}
                      />
                      <button
                        className="zf-btn"
                        style={{ padding: "0.2rem 0.5rem", fontSize: "0.75rem" }}
                        onClick={() => {
                          const pw = (resetPassMap[u.id] || "").trim();
                          if (pw.length < 6) {
                            ui.error("密码至少 6 位");
                            return;
                          }
                          void flowExtApi
                            .resetAccountPassword(u.id, pw)
                            .then(() => {
                              setResetPassMap((m) => ({ ...m, [u.id]: "" }));
                              ui.success(`已重置 ${u.display_name} 的密码`);
                            })
                            .catch((e) => ui.error(String(e)));
                        }}
                      >
                        改密
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
