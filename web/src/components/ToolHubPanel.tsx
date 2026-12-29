import { useCallback, useEffect, useRef, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import { ToolForgeModal } from "./ToolForgeModal";
import { IconX } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type {
  CapabilityRequestItem,
  ToolHubGovernancePolicy,
  ToolHubToolItem,
  ToolHubVersionItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  mode: "tools" | "requests";
  onOpenRun?: (runId: string) => void;
  onRefresh?: () => void;
}

export function ToolHubPanel({ dict, activeProjectId, mode, onOpenRun, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [tools, setTools] = useState<ToolHubToolItem[]>([]);
  const [requests, setRequests] = useState<CapabilityRequestItem[]>([]);
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [runtimeFilter, setRuntimeFilter] = useState("");
  const [statusFilter, setStatusFilter] = useState("");
  const [forgeOpen, setForgeOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const seqRef = useRef(0);

  const [detailTool, setDetailTool] = useState<ToolHubToolItem | null>(null);
  const [detailVersions, setDetailVersions] = useState<ToolHubVersionItem[]>([]);
  const [detailMetrics, setDetailMetrics] = useState<{
    total_invocations: number;
    success_rate: number;
    avg_duration_ms: number;
    failed_invocations: number;
    recent_failures: Array<{ tool_version: string; error_summary?: string | null; invoked_at: string }>;
  } | null>(null);
  const [iterating, setIterating] = useState(false);
  const [policy, setPolicy] = useState<ToolHubGovernancePolicy | null>(null);
  const [policyOpen, setPolicyOpen] = useState(false);

  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedQuery(query.trim()), 250);
    return () => window.clearTimeout(timer);
  }, [query]);

  const loadData = useCallback(async () => {
    const reqId = ++seqRef.current;
    setLoading(true);
    setLoadErr(null);
    try {
      const [tRes, rRes] = await Promise.all([
        flowExtApi.listToolHubTools({
          project_id: activeProjectId,
          q: debouncedQuery || undefined,
          runtime_kind: runtimeFilter || undefined,
          status: statusFilter || undefined,
        }),
        flowExtApi
          .listCapabilityRequests({ project_id: activeProjectId })
          .catch(() => ({ items: [] })),
      ]);
      if (reqId !== seqRef.current) return;
      setTools(tRes.items);
      setRequests(rRes.items);
      if (activeProjectId) {
        void flowExtApi
          .getProjectToolHubPolicy(activeProjectId)
          .then((p) => {
            if (reqId === seqRef.current) setPolicy(p);
          })
          .catch(() => {
            if (reqId === seqRef.current) setPolicy(null);
          });
      } else {
        setPolicy(null);
      }
    } catch (e) {
      if (reqId !== seqRef.current) return;
      const msg = e instanceof Error ? e.message : String(e);
      setLoadErr(msg);
      ui.error(msg);
    } finally {
      if (reqId === seqRef.current) setLoading(false);
    }
  }, [activeProjectId, debouncedQuery, runtimeFilter, statusFilter, ui]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  async function openToolDetail(tool: ToolHubToolItem) {
    try {
      const [res, metrics] = await Promise.all([
        flowExtApi.getToolHubTool(tool.id),
        flowExtApi.getToolHubMetrics(tool.id).catch(() => null),
      ]);
      setDetailTool(res.tool);
      setDetailVersions(res.versions);
      setDetailMetrics(metrics);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleIterateTool(tool: ToolHubToolItem) {
    setIterating(true);
    try {
      const res = await flowExtApi.iterateToolHubTool(tool.id, {
        problem_statement: `基于运行指标与最近失败证据对工具 ${tool.key} 进行 SemVer 自迭代优化。`,
      });
      ui.success(`已发起自迭代研发流 #${res.forge_run.id.slice(0, 8)}`);
      setDetailTool(null);
      await loadData();
      onOpenRun?.(res.forge_run.id);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setIterating(false);
    }
  }

  async function handleDeprecate(tool: ToolHubToolItem) {
    const ok = await ui.confirm({
      title: dict.toolHubDeprecate,
      message: `确定废弃工具「${tool.key}」？已引用该工具的流程运行前将受影响。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.deprecateToolHubTool(tool.id);
      ui.info(`已废弃 ${tool.key}`);
      await loadData();
    } catch (e) {
      ui.error(String(e));
    }
  }

  async function handleRollback(tool: ToolHubToolItem, version: string) {
    const ok = await ui.confirm({
      title: dict.toolHubRollback,
      message: `确定将工具「${tool.key}」回滚至 v${version}？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.rollbackToolHubTool(tool.id, version);
      const refreshed = await flowExtApi.getToolHubTool(tool.id);
      setDetailTool(refreshed.tool);
      setDetailVersions(refreshed.versions);
      ui.success(`已回滚至 v${version}`);
      await loadData();
    } catch (e) {
      ui.error(String(e));
    }
  }

  async function savePolicy() {
    if (!activeProjectId || !policy) return;
    try {
      const saved = await flowExtApi.updateProjectToolHubPolicy(activeProjectId, policy);
      setPolicy(saved);
      ui.success("已更新项目 ToolHub 治理策略");
      setPolicyOpen(false);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      {loadErr && (
        <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", color: "var(--status-danger)", fontSize: "0.82rem" }}>
          <span>加载失败：{loadErr}</span>
          <button type="button" className="zf-btn" onClick={() => void loadData()}>重试</button>
        </div>
      )}
      <div
        className="zf-card"
        style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap", justifyContent: "space-between" }}
      >
        <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
          {mode === "tools" && (
            <>
              <input
                className="zf-input"
                style={{ width: 220 }}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索工具 Key / 名称 / 描述..."
              />
              {loading && <span style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>{dict.loading}</span>}
              <select
                className="zf-select"
                style={{ width: "auto" }}
                value={runtimeFilter}
                onChange={(e) => setRuntimeFilter(e.target.value)}
              >
                <option value="">全部运行时</option>
                <option value="script">script</option>
                <option value="composite">composite</option>
                <option value="http_template">http_template</option>
                <option value="wasm">wasm</option>
                <option value="mcp_adapter">mcp_adapter</option>
              </select>
              <select
                className="zf-select"
                style={{ width: "auto" }}
                value={statusFilter}
                onChange={(e) => setStatusFilter(e.target.value)}
              >
                <option value="">全部状态</option>
                <option value="published">published</option>
                <option value="draft">draft</option>
                <option value="deprecated">deprecated</option>
              </select>
            </>
          )}
        </div>
        <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
          {activeProjectId && policy && (
            <button className="zf-btn" onClick={() => setPolicyOpen((v) => !v)}>
              {dict.toolHubPolicyTitle}
            </button>
          )}
          <button className="zf-btn zf-btn-primary" onClick={() => setForgeOpen(true)}>
            + {dict.requestToolForgeBtn}
          </button>
        </div>
      </div>

      {policyOpen && policy && activeProjectId && (
        <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
          <strong>{dict.toolHubPolicyTitle}</strong>
          <div style={{ display: "flex", gap: "1rem", flexWrap: "wrap", fontSize: "0.84rem" }}>
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input
                type="checkbox"
                checked={policy.require_plan_approval}
                onChange={(e) => setPolicy({ ...policy, require_plan_approval: e.target.checked })}
              />
              {dict.toolHubRequirePlanApproval}
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input
                type="checkbox"
                checked={policy.auto_publish_on_green}
                onChange={(e) => setPolicy({ ...policy, auto_publish_on_green: e.target.checked })}
              />
              {dict.toolHubAutoPublishOnGreen}
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input
                type="checkbox"
                checked={policy.allow_wasm}
                onChange={(e) => setPolicy({ ...policy, allow_wasm: e.target.checked })}
              />
              {dict.toolHubAllowWasm}
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <input
                type="checkbox"
                checked={policy.allow_network_tools}
                onChange={(e) => setPolicy({ ...policy, allow_network_tools: e.target.checked })}
              />
              {dict.toolHubAllowNetwork}
            </label>
          </div>
          <div style={{ display: "flex", gap: "0.5rem", justifyContent: "flex-end" }}>
            <button className="zf-btn" onClick={() => setPolicyOpen(false)}>{dict.cancel}</button>
            <button className="zf-btn zf-btn-primary" onClick={() => void savePolicy()}>
              {dict.toolHubSavePolicy}
            </button>
          </div>
        </div>
      )}

      {mode === "tools" ? (
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(310px, 1fr))", gap: "0.75rem" }}>
          {tools.length === 0 && (
            <div className="zf-card" style={{ opacity: 0.78, fontSize: "0.85rem" }}>
              暂无匹配的 ToolHub 工具，可点击右上角「{dict.requestToolForgeBtn}」通过独立造工具工作流创建并沉淀。
            </div>
          )}
          {tools.map((tool) => (
            <div key={tool.id} className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "space-between" }}>
              <div style={{ display: "grid", gap: "0.35rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <strong style={{ fontSize: "0.92rem" }}>{tool.name}</strong>
                  <span className="zf-badge">{tool.runtime_kind}</span>
                </div>
                <div style={{ fontFamily: "var(--font-mono)", fontSize: "0.75rem", opacity: 0.8 }}>
                  {tool.key} · v{tool.published_version || tool.latest_version}
                </div>
                <div style={{ fontSize: "0.82rem", opacity: 0.9 }}>{tool.description}</div>
                <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                  <span className="zf-badge">{tool.status}</span>
                  <span className="zf-badge">risk: {tool.risk_level}</span>
                  {tool.is_builtin && <span className="zf-badge">builtin</span>}
                  {tool.tags.slice(0, 3).map((tag) => (
                    <span key={tag} className="zf-badge">#{tag}</span>
                  ))}
                </div>
              </div>

              <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", paddingTop: 4 }}>
                <button className="zf-btn" onClick={() => void openToolDetail(tool)}>
                  {dict.toolHubVersions}
                </button>
                {activeProjectId && tool.project_id !== activeProjectId && (
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      void flowExtApi
                        .installToolHubTool(tool.id, activeProjectId)
                        .then(() => {
                          ui.success(`已将工具「${tool.key}」安装到当前项目`);
                          onRefresh?.();
                          return loadData();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    {dict.toolHubInstallToProject}
                  </button>
                )}
                {tool.status !== "published" && (
                  <button
                    className="zf-btn"
                    onClick={() =>
                      void flowExtApi
                        .publishToolHubTool(tool.id)
                        .then(() => {
                          ui.success(`已发布 ${tool.key}`);
                          return loadData();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    {dict.toolHubPublish}
                  </button>
                )}
                {tool.status === "published" && !tool.is_builtin && (
                  <button
                    className="zf-btn"
                    onClick={() => void handleDeprecate(tool)}
                  >
                    {dict.toolHubDeprecate}
                  </button>
                )}
              </div>
            </div>
          ))}
        </div>
      ) : (
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          {requests.length === 0 ? (
            <div style={{ opacity: 0.78, fontSize: "0.85rem" }}>暂无动态能力扩展或造工具研发工单。</div>
          ) : (
            requests.map((req) => (
              <div
                key={req.id}
                style={{
                  border: "1px solid var(--border-subtle)",
                  borderRadius: 8,
                  padding: "0.65rem 0.8rem",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: "0.75rem",
                  flexWrap: "wrap",
                }}
              >
                <div style={{ display: "grid", gap: 4 }}>
                  <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                    <strong>{req.title}</strong>
                    <span className="zf-badge">{req.status}</span>
                    <span className="zf-badge">{req.mode}</span>
                    {req.resolved_tool_key && (
                      <span className="zf-badge">
                        tool: {req.resolved_tool_key}@{req.resolved_tool_version || "latest"}
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: "0.76rem", opacity: 0.8, fontFamily: "var(--font-mono)" }}>
                    #{req.id.slice(0, 8)}
                    {req.origin_run_id ? ` · origin_run=#${req.origin_run_id.slice(0, 8)}` : ""}
                    {req.origin_node_id ? ` (${req.origin_node_id})` : ""}
                  </div>
                  {req.resolution_note && (
                    <div style={{ fontSize: "0.8rem", opacity: 0.88 }}>{req.resolution_note}</div>
                  )}
                </div>
                <div style={{ display: "flex", gap: 6 }}>
                  {req.forge_run_id && onOpenRun && (
                    <button
                      className="zf-btn zf-btn-primary"
                      onClick={() => onOpenRun(req.forge_run_id!)}
                    >
                      {dict.openForgeRunBtn} #{req.forge_run_id.slice(0, 8)} ↗
                    </button>
                  )}
                  {req.origin_run_id && onOpenRun && (
                    <button className="zf-btn" onClick={() => onOpenRun(req.origin_run_id!)}>
                      来源 Run ↗
                    </button>
                  )}
                </div>
              </div>
            ))
          )}
        </div>
      )}

      {detailTool && (
        <div className="zf-modal-backdrop" onClick={() => setDetailTool(null)}>
          <div
            className="zf-card"
            style={{ width: "min(680px, 94vw)", maxHeight: "86vh", overflowY: "auto", display: "grid", gap: "0.7rem" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>
                {detailTool.name} ({detailTool.key}) · v{detailTool.published_version || detailTool.latest_version}
              </strong>
              <button className="zf-btn" onClick={() => setDetailTool(null)}>
                <IconX size={14} />
              </button>
            </div>
            <div style={{ fontSize: "0.84rem" }}>{detailTool.description}</div>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", padding: "0.55rem 0.7rem", borderRadius: 6, background: "var(--bg-subtle)", fontSize: "0.78rem" }}>
              <div style={{ display: "flex", gap: 12, flexWrap: "wrap" }}>
                <span>调用次数: <strong>{detailMetrics?.total_invocations ?? detailTool.usage_count ?? 0}</strong></span>
                <span>成功率: <strong>{detailMetrics ? `${Math.round(detailMetrics.success_rate * 100)}%` : "-"}</strong></span>
                <span>平均耗时: <strong>{detailMetrics ? `${Math.round(detailMetrics.avg_duration_ms)}ms` : "-"}</strong></span>
                <span>失败: <strong>{detailMetrics?.failed_invocations ?? 0}</strong></span>
              </div>
              <button
                className="zf-btn zf-btn-primary"
                style={{ fontSize: "0.76rem", padding: "0.24rem 0.65rem" }}
                disabled={iterating}
                onClick={() => void handleIterateTool(detailTool)}
              >
                {iterating ? "发起中…" : "发起自迭代 (SemVer)"}
              </button>
            </div>
            <div style={{ display: "grid", gap: "0.4rem" }}>
              <strong style={{ fontSize: "0.84rem" }}>{dict.toolHubVersions} ({detailVersions.length})</strong>
              {detailVersions.map((ver) => (
                <div
                  key={ver.id}
                  style={{
                    border: "1px solid var(--border-subtle)",
                    borderRadius: 6,
                    padding: "0.5rem 0.65rem",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 8,
                  }}
                >
                  <div>
                    <div style={{ fontFamily: "var(--font-mono)", fontSize: "0.8rem" }}>
                      v{ver.version}
                      {detailTool.published_version === ver.version ? " · active" : ""}
                    </div>
                    <div style={{ fontSize: "0.76rem", opacity: 0.8 }}>{ver.changelog || "-"}</div>
                  </div>
                  {detailTool.published_version !== ver.version && (
                    <button
                      className="zf-btn"
                      onClick={() => void handleRollback(detailTool, ver.version)}
                    >
                      {dict.toolHubRollback}
                    </button>
                  )}
                </div>
              ))}
            </div>
            <pre
              style={{
                margin: 0,
                padding: 10,
                background: "var(--bg-subtle)",
                borderRadius: 6,
                fontSize: "0.76rem",
                fontFamily: "var(--font-mono)",
                overflowX: "auto",
              }}
            >
              {JSON.stringify(detailTool.spec_json, null, 2)}
            </pre>
          </div>
        </div>
      )}

      {forgeOpen && (
        <ToolForgeModal
          dict={dict}
          projectId={activeProjectId}
          onClose={() => setForgeOpen(false)}
          onCreated={(forgeRunId) => {
            void loadData();
            onOpenRun?.(forgeRunId);
          }}
        />
      )}
    </div>
  );
}
