import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type { ProjectRecord } from "../types/flow";
import type {
  ApiTokenItem,
  BusinessDomainItem,
  HostTrustItem,
  ProjectJoinRequestItem,
  UserGitCredItem,
} from "../types/flowExt";

interface Props {
  activeProjectId: string | null;
  projects: ProjectRecord[];
  onRefresh: () => void;
}

export function AccountGovernancePage({ activeProjectId, projects, onRefresh }: Props) {
  const [tab, setTab] = useState<"tokens" | "domains" | "security">("tokens");
  const [tokens, setTokens] = useState<ApiTokenItem[]>([]);
  const [revealedTok, setRevealedTok] = useState<string | null>(null);
  const [gitCreds, setGitCreds] = useState<UserGitCredItem[]>([]);
  const [domains, setDomains] = useState<BusinessDomainItem[]>([]);
  const [joinReqs, setJoinReqs] = useState<ProjectJoinRequestItem[]>([]);
  const [hosts, setHosts] = useState<HostTrustItem[]>([]);

  const [tokName, setTokName] = useState("");
  const [ghToken, setGhToken] = useState("");
  const [ghUser, setGhUser] = useState("");
  const [gitLabel, setGitLabel] = useState("");
  const [gitSecret, setGitSecret] = useState("");
  const [domSlug, setDomSlug] = useState("");
  const [domName, setDomName] = useState("");
  const [hostVal, setHostVal] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function loadAll() {
    try {
      const [tRes, gRes, dRes, hRes] = await Promise.all([
        flowExtApi.listApiTokens(),
        flowExtApi.listMyGitCreds(),
        flowExtApi.listBusinessDomains(),
        flowExtApi.listHostTrust(),
      ]);
      setTokens(tRes.items);
      setGitCreds(gRes.items);
      setDomains(dRes.items);
      setHosts(hRes.items);
      if (activeProjectId) {
        const jr = await flowExtApi.listJoinRequests(activeProjectId).catch(() => ({ items: [] }));
        setJoinReqs(jr.items);
      }
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div style={{ display: "flex", gap: "0.5rem", alignItems: "center" }}>
        <button className={`zf-btn ${tab === "tokens" ? "zf-btn-primary" : ""}`} onClick={() => setTab("tokens")}>
          API 密钥 & 个人 Git / GitHub
        </button>
        <button className={`zf-btn ${tab === "domains" ? "zf-btn-primary" : ""}`} onClick={() => setTab("domains")}>
          业务域与项目归档 ({domains.length})
        </button>
        <button className={`zf-btn ${tab === "security" ? "zf-btn-primary" : ""}`} onClick={() => setTab("security")}>
          入组审批与受信任主机
        </button>
        {msg && <span style={{ marginLeft: "auto", fontSize: "0.8rem", color: "var(--accent-amber)" }}>{msg}</span>}
      </div>

      {tab === "tokens" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>Personal API Tokens (zf_pat_*)</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="密钥备注名..." value={tokName} onChange={(e) => setTokName(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  tokName.trim() &&
                  void flowExtApi.createApiToken(tokName.trim()).then((res) => {
                    setTokName("");
                    setRevealedTok(res.token);
                    void loadAll();
                  })
                }
              >
                生成密钥
              </button>
            </div>
            {revealedTok && (
              <pre style={{ margin: 0, padding: "0.5rem", background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.75rem", overflowX: "auto" }}>
                {revealedTok}
              </pre>
            )}
            {tokens.map((t) => (
              <div key={t.id} style={{ padding: "0.45rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.82rem" }}>{t.name} ({t.token_prefix}…)</span>
                <div style={{ display: "flex", gap: "0.35rem" }}>
                  <button className="zf-btn" onClick={() => void flowExtApi.revealApiToken(t.id).then((r) => setRevealedTok(r.token))}>显示</button>
                  <button className="zf-btn" onClick={() => void flowExtApi.revokeApiToken(t.id).then(loadAll)}>吊销</button>
                </div>
              </div>
            ))}
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>个人 GitHub PAT 与 Git SSH/HTTP 凭据</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="GitHub 用户名" value={ghUser} onChange={(e) => setGhUser(e.target.value)} />
              <input className="zf-input" type="password" placeholder="ghp_..." value={ghToken} onChange={(e) => setGhToken(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => ghToken.trim() && void flowExtApi.connectGithub(ghToken, ghUser).then(() => { setGhToken(""); setMsg("GitHub 已连接"); })}>
                绑定
              </button>
            </div>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="Git 凭据标签" value={gitLabel} onChange={(e) => setGitLabel(e.target.value)} />
              <input className="zf-input" type="password" placeholder="Token / 私钥" value={gitSecret} onChange={(e) => setGitSecret(e.target.value)} />
              <button className="zf-btn" onClick={() => gitLabel.trim() && gitSecret.trim() && void flowExtApi.addMyGitCred({ kind: "http_token", label: gitLabel.trim(), secret: gitSecret.trim() }).then(() => { setGitLabel(""); setGitSecret(""); void loadAll(); })}>
                添加
              </button>
            </div>
            {gitCreds.map((g) => (
              <div key={g.id} style={{ padding: "0.45rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.82rem" }}>{g.label} ({g.kind})</span>
                <button className="zf-btn" onClick={() => void flowExtApi.deleteMyGitCred(g.id).then(loadAll)}>删除</button>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "domains" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>业务域目录管理</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="slug (如 trade)" value={domSlug} onChange={(e) => setDomSlug(e.target.value)} />
              <input className="zf-input" placeholder="业务域名称" value={domName} onChange={(e) => setDomName(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => domSlug.trim() && domName.trim() && void flowExtApi.createBusinessDomain({ slug: domSlug.trim(), name: domName.trim() }).then(() => { setDomSlug(""); setDomName(""); void loadAll(); })}>
                新建
              </button>
            </div>
            {domains.map((d) => (
              <div key={d.id} style={{ padding: "0.5rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span><strong>{d.name}</strong> ({d.slug})</span>
                <div style={{ display: "flex", gap: "0.35rem" }}>
                  {activeProjectId && (
                    <button className="zf-btn" onClick={() => void flowExtApi.assignProjectDomain(activeProjectId, d.id).then(() => setMsg(`当前项目已归属「${d.name}」`))}>
                      绑定当前项目
                    </button>
                  )}
                  <button className="zf-btn" onClick={() => void flowExtApi.deleteBusinessDomain(d.id).then(loadAll)}>删除</button>
                </div>
              </div>
            ))}
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>项目归档 / 恢复生命周期</h4>
            {projects.map((p) => (
              <div key={p.id} style={{ padding: "0.5rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>{p.name} ({p.slug})</span>
                <div style={{ display: "flex", gap: "0.35rem" }}>
                  <button className="zf-btn" onClick={() => void flowExtApi.archiveProject(p.id).then(onRefresh)}>归档</button>
                  <button className="zf-btn" onClick={() => void flowExtApi.restoreProject(p.id).then(onRefresh)}>恢复</button>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "security" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>项目入组申请审批</h4>
            {joinReqs.map((jr) => (
              <div key={jr.id} style={{ padding: "0.5rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.82rem" }}>{jr.requested_role} · {jr.reason} <span className="zf-badge">{jr.status}</span></span>
                {jr.status === "pending" && (
                  <div style={{ display: "flex", gap: "0.35rem" }}>
                    <button className="zf-btn zf-btn-primary" onClick={() => void flowExtApi.decideJoinRequest(jr.id, true).then(loadAll)}>同意</button>
                    <button className="zf-btn" onClick={() => void flowExtApi.decideJoinRequest(jr.id, false).then(loadAll)}>拒绝</button>
                  </div>
                )}
              </div>
            ))}
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>平台受信任 Git 主机 (SSH / HTTPS Pinning)</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="github.com" value={hostVal} onChange={(e) => setHostVal(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => hostVal.trim() && void flowExtApi.saveHostTrust({ kind: "ssh", host: hostVal.trim() }).then(() => { setHostVal(""); void loadAll(); })}>
                添加信任
              </button>
            </div>
            {hosts.map((h) => (
              <div key={h.id} style={{ padding: "0.45rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.82rem" }}>{h.kind}://{h.host}:{h.port}</span>
                <button className="zf-btn" onClick={() => void flowExtApi.deleteHostTrust(h.id).then(loadAll)}>移除</button>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
