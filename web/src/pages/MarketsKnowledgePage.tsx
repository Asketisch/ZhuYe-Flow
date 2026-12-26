import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { ToolHubPanel } from "../components/ToolHubPanel";
import { IconCheck, IconSearch, IconTrash, IconX } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { McpServerRecord, SkillRecord } from "../types/flow";
import type {
  KnowledgeConnectorItem,
  KnowledgeSearchHitItem,
  KnowledgeUsageItem,
  McpMarketItem,
  SkillHubItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  onOpenRun?: (runId: string) => void;
  onRefresh: () => void;
}

const KB_PRESETS: Array<{ provider: string; label: string; defaultUrl: string; placeholder: string }> = [
  { provider: "weknora", label: "WeKnora", defaultUrl: "https://weknora.example.com/api/v1", placeholder: "kb_xxx" },
  { provider: "notion", label: "Notion", defaultUrl: "https://api.notion.com/v1", placeholder: "database_or_page_id" },
  { provider: "feishu", label: "飞书知识库", defaultUrl: "https://open.feishu.cn/open-apis", placeholder: "space_id" },
  { provider: "obsidian", label: "Obsidian Vault", defaultUrl: "file:///path/to/vault", placeholder: "vault_name" },
  { provider: "siyuan", label: "思源笔记", defaultUrl: "http://127.0.0.1:6806", placeholder: "notebook_id" },
  { provider: "local", label: "本地目录", defaultUrl: "./docs", placeholder: "docs" },
  { provider: "mcp", label: "MCP 检索源", defaultUrl: "stdio://knowledge-mcp", placeholder: "index" },
];

export function MarketsKnowledgePage({ dict, activeProjectId, onOpenRun, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [subTab, setSubTab] = useState<
    "toolhub" | "cap_requests" | "knowledge" | "usage" | "mcp" | "skillhub"
  >("toolhub");
  const [connectors, setConnectors] = useState<KnowledgeConnectorItem[]>([]);
  const [usageLogs, setUsageLogs] = useState<KnowledgeUsageItem[]>([]);
  const [hits, setHits] = useState<KnowledgeSearchHitItem[]>([]);
  const [mcpItems, setMcpItems] = useState<McpMarketItem[]>([]);
  const [skillItems, setSkillItems] = useState<SkillHubItem[]>([]);
  const [installedMcps, setInstalledMcps] = useState<McpServerRecord[]>([]);
  const [installedSkills, setInstalledSkills] = useState<SkillRecord[]>([]);

  const [kbScope, setKbScope] = useState<"project" | "user" | "platform">(activeProjectId ? "project" : "platform");
  const [kbName, setKbName] = useState("");
  const [kbProvider, setKbProvider] = useState("weknora");
  const [kbDesc, setKbDesc] = useState("");
  const [kbUrl, setKbUrl] = useState("");
  const [kbId, setKbId] = useState("");
  const [kbToken, setKbToken] = useState("");
  const [searchQ, setSearchQ] = useState("");
  const [searchConnId, setSearchConnId] = useState("");

  const [marketQ, setMarketQ] = useState("");
  const [detailMcp, setDetailMcp] = useState<McpMarketItem | null>(null);
  const [detailSkill, setDetailSkill] = useState<SkillHubItem | null>(null);

  async function loadAll() {
    try {
      const [kRes, mRes, sRes, uRes, myMcp, mySk] = await Promise.all([
        flowExtApi.listKnowledge(activeProjectId || undefined),
        flowExtApi.listMcpMarket(marketQ),
        flowExtApi.listSkillHub(marketQ),
        flowExtApi.listKnowledgeUsage(activeProjectId || undefined).catch(() => ({ items: [] })),
        flowApi.listMcps(activeProjectId || undefined).catch(() => ({ items: [] })),
        flowApi.listSkills(activeProjectId || undefined).catch(() => ({ items: [] })),
      ]);
      setConnectors(kRes.items);
      setMcpItems(mRes.items);
      setSkillItems(sRes.items);
      setUsageLogs(uRes.items);
      setInstalledMcps(myMcp.items);
      setInstalledSkills(mySk.items);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId, marketQ]);

  async function handleAddKb() {
    if (!kbName.trim()) {
      ui.error("请填写知识库名称");
      return;
    }
    try {
      await flowExtApi.createKnowledge({
        scope: kbScope,
        project_id: kbScope === "project" ? activeProjectId : null,
        provider: kbProvider,
        name: kbName.trim(),
        description: kbDesc.trim(),
        base_url: kbUrl.trim(),
        kb_id: kbId.trim(),
        api_token: kbToken.trim() || undefined,
      });
      setKbName("");
      setKbDesc("");
      setKbUrl("");
      setKbId("");
      setKbToken("");
      ui.success("知识库连接器已保存");
      await loadAll();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleSearchKb() {
    if (!searchQ.trim()) return;
    try {
      const res = await flowExtApi.searchKnowledge(
        searchQ.trim(),
        activeProjectId || undefined,
        searchConnId || undefined,
      );
      setHits(res.items);
      void loadAll();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
        <button className={`zf-btn ${subTab === "toolhub" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("toolhub")}>
          {dict.toolHubTab}
        </button>
        <button className={`zf-btn ${subTab === "cap_requests" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("cap_requests")}>
          {dict.capabilityRequestsTab}
        </button>
        <button className={`zf-btn ${subTab === "knowledge" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("knowledge")}>
          知识库连接器 ({connectors.length})
        </button>
        <button className={`zf-btn ${subTab === "usage" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("usage")}>
          检索调用审计 ({usageLogs.length})
        </button>
        <button className={`zf-btn ${subTab === "mcp" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("mcp")}>
          MCP 官方市场 ({mcpItems.length})
        </button>
        <button className={`zf-btn ${subTab === "skillhub" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("skillhub")}>
          SkillHub 技能商店 ({skillItems.length})
        </button>
      </div>

      {subTab === "toolhub" && (
        <ToolHubPanel
          dict={dict}
          activeProjectId={activeProjectId}
          mode="tools"
          onOpenRun={onOpenRun}
          onRefresh={onRefresh}
        />
      )}

      {subTab === "cap_requests" && (
        <ToolHubPanel
          dict={dict}
          activeProjectId={activeProjectId}
          mode="requests"
          onOpenRun={onOpenRun}
          onRefresh={onRefresh}
        />
      )}

      {subTab === "knowledge" && (
        <div style={{ display: "grid", gap: "0.9rem" }}>
          <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
              <h4 style={{ margin: 0 }}>新增团队 / 个人知识库连接器</h4>
              <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                {KB_PRESETS.map((p) => (
                  <button
                    key={p.provider}
                    className={`zf-btn ${kbProvider === p.provider ? "zf-btn-primary" : ""}`}
                    style={{ fontSize: "0.73rem", padding: "0.18rem 0.5rem" }}
                    onClick={() => {
                      setKbProvider(p.provider);
                      if (!kbUrl) setKbUrl(p.defaultUrl);
                    }}
                  >
                    {p.label}
                  </button>
                ))}
              </div>
            </div>

            <div style={{ display: "grid", gridTemplateColumns: "130px 1fr 1fr 1fr", gap: "0.5rem" }}>
              <select className="zf-select" value={kbScope} onChange={(e) => setKbScope(e.target.value as typeof kbScope)}>
                <option value="project">项目共享</option>
                <option value="user">个人私有</option>
                <option value="platform">平台全局</option>
              </select>
              <input className="zf-input" placeholder="连接器名称（如 架构规范库）" value={kbName} onChange={(e) => setKbName(e.target.value)} />
              <input className="zf-input" placeholder="服务端点 URL 或路径" value={kbUrl} onChange={(e) => setKbUrl(e.target.value)} />
              <input className="zf-input" placeholder={KB_PRESETS.find((x) => x.provider === kbProvider)?.placeholder || "kb_id"} value={kbId} onChange={(e) => setKbId(e.target.value)} />
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1.3fr 1fr auto", gap: "0.5rem" }}>
              <input className="zf-input" placeholder="知识领域与用途说明" value={kbDesc} onChange={(e) => setKbDesc(e.target.value)} />
              <input className="zf-input" type="password" placeholder="API Token / 密钥（可选，AES-GCM 加密）" value={kbToken} onChange={(e) => setKbToken(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => void handleAddKb()}>
                保存连接器
              </button>
            </div>
          </div>

          <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <h4 style={{ margin: 0 }}>联合知识检索测试</h4>
            <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
              <select className="zf-select" style={{ width: 200 }} value={searchConnId} onChange={(e) => setSearchConnId(e.target.value)}>
                <option value="">全部已启用连接器</option>
                {connectors.map((c) => (
                  <option key={c.id} value={c.id}>{c.name} ({c.provider})</option>
                ))}
              </select>
              <input
                className="zf-input"
                style={{ flex: 1 }}
                placeholder="输入检索关键词测试命中与相关性评分..."
                value={searchQ}
                onChange={(e) => setSearchQ(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && void handleSearchKb()}
              />
              <button
                className="zf-btn"
                disabled
                title="外部知识库真实检索 Provider 尚未接入（后端返回 501 Not Implemented）"
              >
                <IconSearch size={13} /> 检索（后端尚未实现）
              </button>
            </div>
            {hits.length > 0 && (
              <div style={{ display: "grid", gap: "0.45rem" }}>
                {hits.map((h, i) => (
                  <div key={i} style={{ padding: "0.6rem", borderRadius: 6, background: "var(--bg-subtle)", display: "grid", gap: 3 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <div>
                        <strong>{h.title}</strong> <span className="zf-badge">{h.provider}</span>
                      </div>
                      <span className="zf-badge">score {(h.score * 100).toFixed(0)}%</span>
                    </div>
                    <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{h.snippet}</div>
                    <div style={{ fontSize: "0.73rem", fontFamily: "var(--font-mono)", color: "var(--accent-amber)" }}>{h.source_path}</div>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(295px, 1fr))", gap: "0.75rem" }}>
            {connectors.map((c) => (
              <div key={c.id} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: "0.45rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong>{c.name}</strong>
                  <div style={{ display: "flex", gap: 4 }}>
                    <span className="zf-badge">{c.provider}</span>
                    <span className="zf-badge">{c.scope}</span>
                  </div>
                </div>
                <div style={{ fontSize: "0.77rem", color: "var(--text-muted)" }}>
                  状态: {c.enabled ? "启用" : "停用"} · 探测: {c.last_check_status}
                </div>
                <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis" }}>
                  {c.description || c.base_url || c.kb_id || "-"}
                </div>
                <div style={{ display: "flex", gap: "0.35rem", marginTop: 4 }}>
                  <button
                    className="zf-btn"
                    onClick={() =>
                      void flowExtApi.checkKnowledge(c.id).then(() => loadAll()).then(() => ui.success("探活完成")).catch((e) => ui.error(String(e)))
                    }
                  >
                    探活
                  </button>
                  <button
                    className="zf-btn"
                    onClick={() =>
                      void flowExtApi.toggleKnowledge(c.id).then(() => loadAll()).catch((e) => ui.error(String(e)))
                    }
                  >
                    {c.enabled ? "停用" : "启用"}
                  </button>
                  <button
                    className="zf-btn zf-btn-danger"
                    onClick={() =>
                      void flowExtApi.deleteKnowledge(c.id).then(() => loadAll()).then(() => ui.info("连接器已删除")).catch((e) => ui.error(String(e)))
                    }
                  >
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {subTab === "usage" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <h4 style={{ margin: 0 }}>知识检索调用历史 ({usageLogs.length})</h4>
          {usageLogs.length === 0 ? (
            <div style={{ fontSize: "0.83rem", color: "var(--text-muted)" }}>暂无检索记录。</div>
          ) : (
            <table className="zf-table">
              <thead>
                <tr>
                  <th>工具/动作</th>
                  <th>检索关键词</th>
                  <th>命中数</th>
                  <th>耗时</th>
                  <th>状态</th>
                  <th>时间</th>
                </tr>
              </thead>
              <tbody>
                {usageLogs.map((u) => (
                  <tr key={u.id}>
                    <td><code>{u.tool_name}</code></td>
                    <td>{u.query}</td>
                    <td>{u.hit_count}</td>
                    <td>{u.latency_ms}ms</td>
                    <td><span className="zf-badge">{u.status}</span></td>
                    <td style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>{new Date(u.created_at).toLocaleString()}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}

      {(subTab === "mcp" || subTab === "skillhub") && (
        <div style={{ display: "grid", gap: "0.75rem" }}>
          <input className="zf-input" placeholder="按名称、分类或标签过滤市场清单..." value={marketQ} onChange={(e) => setMarketQ(e.target.value)} />
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(285px, 1fr))", gap: "0.75rem" }}>
            {subTab === "mcp" &&
              mcpItems.map((m) => {
                const isInstalled = installedMcps.some((im) => im.key === m.slug);
                return (
                  <div key={m.slug} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: "0.45rem" }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong>{m.name}</strong>
                      <div style={{ display: "flex", gap: 4 }}>
                        <span className="zf-badge">{m.transport}</span>
                        {isInstalled && (
                          <span className="zf-badge" style={{ color: "var(--status-success)", borderColor: "var(--status-success)" }}>
                            <IconCheck size={11} /> 已安装
                          </span>
                        )}
                      </div>
                    </div>
                    <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{m.description}</div>
                    {m.tags && (
                      <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                        {m.tags.map((t) => <span key={t} className="zf-badge" style={{ fontSize: "0.68rem" }}>{t}</span>)}
                      </div>
                    )}
                    <div style={{ display: "flex", gap: 6, marginTop: 4 }}>
                      <button className="zf-btn" onClick={() => setDetailMcp(m)}>详情</button>
                      <button
                        className="zf-btn zf-btn-primary"
                        onClick={() =>
                          void flowExtApi
                            .installMcpMarket(m.slug, activeProjectId)
                            .then(() => {
                              ui.success(`已安装 MCP「${m.name}」`);
                              onRefresh();
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        {isInstalled ? "更新安装" : "安装到项目"}
                      </button>
                    </div>
                  </div>
                );
              })}

            {subTab === "skillhub" &&
              skillItems.map((sk) => {
                const isInstalled = installedSkills.some((is) => is.key === sk.slug);
                return (
                  <div key={sk.slug} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: "0.45rem" }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong>{sk.name}</strong>
                      <span className="zf-badge">★ {sk.score} · v{sk.version}</span>
                    </div>
                    <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{sk.description}</div>
                    <div style={{ fontSize: "0.74rem", color: "var(--text-muted)", display: "flex", gap: 6, alignItems: "center" }}>
                      <span>下载 {sk.downloads}</span>
                      {isInstalled && <span className="zf-badge" style={{ color: "var(--status-success)" }}>已安装</span>}
                    </div>
                    <div style={{ display: "flex", gap: 6, marginTop: 4 }}>
                      <button className="zf-btn" onClick={() => setDetailSkill(sk)}>查看详情</button>
                      <button
                        className="zf-btn zf-btn-primary"
                        onClick={() =>
                          void flowExtApi
                            .installSkillHub(sk.slug, activeProjectId)
                            .then(() => {
                              ui.success(`已安装技能「${sk.name}」`);
                              onRefresh();
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        {isInstalled ? "覆盖更新" : "安装技能"}
                      </button>
                    </div>
                  </div>
                );
              })}
          </div>
        </div>
      )}

      {/* MCP 详情弹窗 */}
      {detailMcp && (
        <div className="zf-modal-backdrop" onClick={() => setDetailMcp(null)}>
          <div className="zf-card" style={{ width: "min(560px, 94vw)", display: "grid", gap: 10 }} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>{detailMcp.name} ({detailMcp.slug})</strong>
              <button className="zf-btn" onClick={() => setDetailMcp(null)}><IconX size={13} /></button>
            </div>
            <div style={{ fontSize: "0.84rem" }}>{detailMcp.description}</div>
            <pre style={{ margin: 0, padding: 10, background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.78rem", fontFamily: "var(--font-mono)" }}>
              {JSON.stringify(detailMcp, null, 2)}
            </pre>
          </div>
        </div>
      )}

      {/* Skill 详情弹窗 */}
      {detailSkill && (
        <div className="zf-modal-backdrop" onClick={() => setDetailSkill(null)}>
          <div className="zf-card" style={{ width: "min(560px, 94vw)", display: "grid", gap: 10 }} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>{detailSkill.name} · v{detailSkill.version}</strong>
              <button className="zf-btn" onClick={() => setDetailSkill(null)}><IconX size={13} /></button>
            </div>
            <div style={{ fontSize: "0.84rem" }}>{detailSkill.description}</div>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <span className="zf-badge">质量评分 ★ {detailSkill.score}</span>
              <span className="zf-badge">安装量 {detailSkill.downloads}</span>
              <span className="zf-badge">内含 references/checklist.md</span>
            </div>
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                void flowExtApi
                  .installSkillHub(detailSkill.slug, activeProjectId)
                  .then(() => {
                    ui.success(`已安装技能「${detailSkill.name}」`);
                    setDetailSkill(null);
                    onRefresh();
                    return loadAll();
                  })
                  .catch((e) => ui.error(String(e)))
              }
            >
              立即安装到当前项目
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
