import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type {
  KnowledgeConnectorItem,
  KnowledgeSearchHitItem,
  McpMarketItem,
  SkillHubItem,
} from "../types/flowExt";

interface Props {
  activeProjectId: string | null;
  onRefresh: () => void;
}

export function MarketsKnowledgePage({ activeProjectId, onRefresh }: Props) {
  const [subTab, setSubTab] = useState<"knowledge" | "mcp" | "skillhub">("knowledge");
  const [connectors, setConnectors] = useState<KnowledgeConnectorItem[]>([]);
  const [hits, setHits] = useState<KnowledgeSearchHitItem[]>([]);
  const [mcpItems, setMcpItems] = useState<McpMarketItem[]>([]);
  const [skillItems, setSkillItems] = useState<SkillHubItem[]>([]);

  const [kbName, setKbName] = useState("");
  const [kbProvider, setKbProvider] = useState("weknora");
  const [kbDesc, setKbDesc] = useState("");
  const [kbUrl, setKbUrl] = useState("");
  const [kbId, setKbId] = useState("");
  const [searchQ, setSearchQ] = useState("");
  const [marketQ, setMarketQ] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function loadAll() {
    try {
      const [kRes, mRes, sRes] = await Promise.all([
        flowExtApi.listKnowledge(activeProjectId || undefined),
        flowExtApi.listMcpMarket(marketQ),
        flowExtApi.listSkillHub(marketQ),
      ]);
      setConnectors(kRes.items);
      setMcpItems(mRes.items);
      setSkillItems(sRes.items);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId, marketQ]);

  async function handleAddKb() {
    if (!kbName.trim()) return;
    setMsg(null);
    try {
      await flowExtApi.createKnowledge({
        scope: activeProjectId ? "project" : "platform",
        project_id: activeProjectId,
        provider: kbProvider,
        name: kbName.trim(),
        description: kbDesc.trim(),
        base_url: kbUrl.trim(),
        kb_id: kbId.trim(),
      });
      setKbName("");
      setKbDesc("");
      setKbUrl("");
      setKbId("");
      setMsg("知识库连接器已保存");
      await loadAll();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleSearchKb() {
    if (!searchQ.trim()) return;
    try {
      const res = await flowExtApi.searchKnowledge(searchQ.trim(), activeProjectId || undefined);
      setHits(res.items);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div style={{ display: "flex", gap: "0.5rem", alignItems: "center" }}>
        <button className={`zf-btn ${subTab === "knowledge" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("knowledge")}>
          我的知识库 ({connectors.length})
        </button>
        <button className={`zf-btn ${subTab === "mcp" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("mcp")}>
          MCP 官方市场 ({mcpItems.length})
        </button>
        <button className={`zf-btn ${subTab === "skillhub" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("skillhub")}>
          SkillHub 技能商店 ({skillItems.length})
        </button>
        {msg && <span style={{ marginLeft: "auto", fontSize: "0.82rem", color: "var(--accent-amber)" }}>{msg}</span>}
      </div>

      {subTab === "knowledge" && (
        <div style={{ display: "grid", gridTemplateColumns: "360px 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>新增只读知识库连接器</h4>
            <select className="zf-select" value={kbProvider} onChange={(e) => setKbProvider(e.target.value)}>
              <option value="weknora">WeKnora 企业知识库</option>
              <option value="obsidian">Obsidian Vault</option>
              <option value="notion">Notion Workspace</option>
              <option value="siyuan">思源笔记 (SiYuan)</option>
              <option value="feishu">飞书知识库</option>
              <option value="local">本地 Markdown 文档库</option>
              <option value="mcp">自定义 Knowledge MCP</option>
            </select>
            <input className="zf-input" placeholder="连接名称 (如：研发架构维基)" value={kbName} onChange={(e) => setKbName(e.target.value)} />
            <input className="zf-input" placeholder="服务地址 (可选)" value={kbUrl} onChange={(e) => setKbUrl(e.target.value)} />
            <input className="zf-input" placeholder="知识库 ID / 目录" value={kbId} onChange={(e) => setKbId(e.target.value)} />
            <input className="zf-input" placeholder="内容简介（自动注入 Agent 提示词摘要）" value={kbDesc} onChange={(e) => setKbDesc(e.target.value)} />
            <button className="zf-btn zf-btn-primary" onClick={() => void handleAddKb()}>保存连接器</button>
          </div>

          <div style={{ display: "grid", gap: "0.75rem", alignContent: "start" }}>
            <div className="zf-card" style={{ padding: "0.8rem", display: "flex", gap: "0.5rem" }}>
              <input className="zf-input" placeholder="联合检索全部已启用知识库..." value={searchQ} onChange={(e) => setSearchQ(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => void handleSearchKb()}>搜索知识</button>
            </div>
            {hits.length > 0 && (
              <div className="zf-card" style={{ padding: "0.8rem", display: "grid", gap: "0.4rem" }}>
                <strong style={{ fontSize: "0.88rem" }}>检索命中结果 ({hits.length})</strong>
                {hits.map((h, i) => (
                  <div key={i} style={{ padding: "0.45rem", background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.82rem" }}>
                    <div><strong>{h.title}</strong> · [{h.provider}] ({h.score.toFixed(2)})</div>
                    <div style={{ color: "var(--text-muted)" }}>{h.snippet}</div>
                  </div>
                ))}
              </div>
            )}
            <div style={{ display: "grid", gap: "0.5rem" }}>
              {connectors.map((c) => (
                <div key={c.id} className="zf-card" style={{ padding: "0.75rem", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <div>
                    <div style={{ fontWeight: 600 }}>{c.name} <span className="zf-badge">{c.provider}</span> <span className="zf-badge">{c.last_check_status}</span></div>
                    <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>{c.description || c.base_url || c.kb_id}</div>
                  </div>
                  <div style={{ display: "flex", gap: "0.4rem" }}>
                    <button className="zf-btn" onClick={() => void flowExtApi.checkKnowledge(c.id).then(loadAll)}>探活</button>
                    <button className="zf-btn" onClick={() => void flowExtApi.toggleKnowledge(c.id).then(loadAll)}>{c.enabled ? "已启用" : "已停用"}</button>
                    <button className="zf-btn" onClick={() => void flowExtApi.deleteKnowledge(c.id).then(loadAll)}>删除</button>
                  </div>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {(subTab === "mcp" || subTab === "skillhub") && (
        <div style={{ display: "grid", gap: "0.75rem" }}>
          <input className="zf-input" style={{ maxWidth: 360 }} placeholder="按关键词搜索市场..." value={marketQ} onChange={(e) => setMarketQ(e.target.value)} />
          {subTab === "mcp" && (
            <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(300px, 1fr))", gap: "0.75rem" }}>
              {mcpItems.map((m) => (
                <div key={m.slug} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: "0.5rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <strong>{m.name}</strong>
                    <span className="zf-badge">{m.transport}</span>
                  </div>
                  <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{m.description}</div>
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      void flowExtApi.installMcpMarket(m.slug, activeProjectId).then(() => {
                        setMsg(`已安装 MCP: ${m.name}`);
                        onRefresh();
                      })
                    }
                  >
                    一键安装到{activeProjectId ? "当前项目" : "平台"}
                  </button>
                </div>
              ))}
            </div>
          )}
          {subTab === "skillhub" && (
            <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(300px, 1fr))", gap: "0.75rem" }}>
              {skillItems.map((s) => (
                <div key={s.slug} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: "0.5rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <strong>{s.name}</strong>
                    <span className="zf-badge">v{s.version} · ★ {s.score}</span>
                  </div>
                  <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{s.description}</div>
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      void flowExtApi.installSkillHub(s.slug, activeProjectId).then(() => {
                        setMsg(`已安装技能: ${s.name}`);
                        onRefresh();
                      })
                    }
                  >
                    安装到技能目录
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
