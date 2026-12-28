import { useEffect, useMemo, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type {
  ExecutorCatalogItem,
  ExecutorModelConfigItem,
  ModelApiProtocol,
} from "../../types/flowExt";
import { IconCheck, IconPlus, IconRefresh, IconTrash, IconX } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  isAdmin: boolean;
  executors: ExecutorCatalogItem[];
  focusExecutorId?: string | null;
  onChanged: () => void;
}

type ConfigScope = "user_personal" | "project_shared" | "platform_shared";

const PROTOCOL_PLACEHOLDERS: Record<ModelApiProtocol, string> = {
  openai_compat: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com",
  google: "https://generativelanguage.googleapis.com",
  ollama: "http://127.0.0.1:11434",
};

const PROTOCOL_LABELS: Record<ModelApiProtocol, string> = {
  openai_compat: "OpenAI Compatible (/v1/models)",
  anthropic: "Anthropic Messages (/v1/models)",
  google: "Google Gemini (/v1beta/models)",
  ollama: "Ollama Native (/api/tags)",
};

function defaultProtocolFor(executorId: string): ModelApiProtocol {
  const id = executorId.toLowerCase();
  if (id === "claude-code") return "anthropic";
  if (id === "gemini-cli" || id === "antigravity") return "google";
  return "openai_compat";
}

function asProtocol(raw: string | null | undefined, executorId: string): ModelApiProtocol {
  if (raw === "openai_compat" || raw === "anthropic" || raw === "google" || raw === "ollama") {
    return raw;
  }
  return defaultProtocolFor(executorId);
}

/**
 * 全 Agent 模型与端点配置面板：支持三级作用域、密文 API Key、协议选择、在线拉取模型清单与自定义模型管理。
 */
export function ExecutorModelConfigPanel({
  dict,
  activeProjectId,
  isAdmin,
  executors,
  focusExecutorId,
  onChanged,
}: Props) {
  const ui = useUiFeedback();
  const [scope, setScope] = useState<ConfigScope>("user_personal");
  const [configs, setConfigs] = useState<ExecutorModelConfigItem[]>([]);
  const [selectedId, setSelectedId] = useState<string>(focusExecutorId || "zhuye");
  const [loading, setLoading] = useState(false);

  // 当前表单状态
  const [apiProtocol, setApiProtocol] = useState<ModelApiProtocol>("openai_compat");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [clearApiKey, setClearApiKey] = useState(false);
  const [defaultModel, setDefaultModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [enabled, setEnabled] = useState(true);
  const [modelFilter, setModelFilter] = useState("");
  const [customModelInput, setCustomModelInput] = useState("");

  const [saving, setSaving] = useState(false);
  const [fetching, setFetching] = useState(false);
  const [fetchHint, setFetchHint] = useState<string | null>(null);

  async function loadConfigs() {
    setLoading(true);
    try {
      const res = await flowExtApi.listExecutorConfigs(activeProjectId || undefined);
      setConfigs(res.items || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void loadConfigs();
  }, [activeProjectId]);

  useEffect(() => {
    if (focusExecutorId) {
      setSelectedId(focusExecutorId);
    } else if (!executors.some((e) => e.id === selectedId) && executors[0]) {
      setSelectedId(executors[0].id);
    }
  }, [focusExecutorId, executors]);

  useEffect(() => {
    if (scope === "project_shared" && !activeProjectId) {
      setScope("user_personal");
    } else if (scope === "platform_shared" && !isAdmin) {
      setScope("user_personal");
    }
  }, [activeProjectId, isAdmin, scope]);

  const currentCfg = useMemo(
    () =>
      configs.find((c) => {
        if (c.executor_id.toLowerCase() !== selectedId.toLowerCase()) return false;
        if (c.scope !== scope) return false;
        if (scope === "project_shared") return c.project_id === activeProjectId;
        return true;
      }) ?? null,
    [configs, selectedId, scope, activeProjectId],
  );

  const selectedExec = useMemo(
    () => executors.find((e) => e.id === selectedId) ?? null,
    [executors, selectedId],
  );

  // 切换作用域或执行器时同步表单
  useEffect(() => {
    setApiKeyInput("");
    setClearApiKey(false);
    setFetchHint(null);
    setModelFilter("");
    setCustomModelInput("");
    if (currentCfg) {
      setApiProtocol(asProtocol(currentCfg.api_protocol, selectedId));
      setBaseUrl(currentCfg.base_url || "");
      setDefaultModel(currentCfg.default_model || "");
      setModels(currentCfg.models || []);
      setEnabled(currentCfg.enabled);
    } else {
      setApiProtocol(asProtocol(selectedExec?.api_protocol, selectedId));
      setBaseUrl("");
      setDefaultModel("");
      setModels([]);
      setEnabled(true);
    }
  }, [currentCfg, selectedId, scope, selectedExec?.api_protocol]);

  const scopeLabel = (sc: string) =>
    sc === "user_personal"
      ? dict.modelCfgScopePersonal
      : sc === "project_shared"
        ? dict.modelCfgScopeProject
        : sc === "platform_shared"
          ? dict.modelCfgScopePlatform
          : sc;

  const filteredModels = useMemo(() => {
    const q = modelFilter.trim().toLowerCase();
    return q ? models.filter((m) => m.toLowerCase().includes(q)) : models;
  }, [models, modelFilter]);

  async function handleFetchModels() {
    const targetUrl = baseUrl.trim();
    if (!targetUrl && !currentCfg?.base_url) {
      ui.error(dict.modelCfgFetchNeedUrl);
      return;
    }
    setFetching(true);
    setFetchHint(null);
    try {
      const res = await flowExtApi.fetchExecutorModels({
        config_id: currentCfg?.id ?? null,
        executor_id: selectedId,
        api_protocol: apiProtocol,
        base_url: targetUrl || undefined,
        api_key: apiKeyInput.trim() || undefined,
        persist: Boolean(currentCfg),
      });
      const fetchedIds = res.models.map((m) => m.id);
      const merged = Array.from(new Set([...fetchedIds, ...models]));
      setModels(merged);
      if (!defaultModel.trim() && fetchedIds[0]) {
        setDefaultModel(fetchedIds[0]);
      }
      setFetchHint(`${res.endpoint_url} → ${res.count} models${res.persisted ? " (cached)" : ""}`);
      ui.success(`${dict.modelCfgFetchBtn}: ${res.count}`);
      if (res.persisted) {
        await loadConfigs();
        onChanged();
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      setFetchHint(msg);
      ui.error(msg);
    } finally {
      setFetching(false);
    }
  }

  async function handleSave() {
    setSaving(true);
    try {
      await flowExtApi.upsertExecutorConfig({
        scope,
        project_id: scope === "project_shared" ? activeProjectId : null,
        executor_id: selectedId,
        api_protocol: apiProtocol,
        base_url: baseUrl.trim(),
        api_key: apiKeyInput.trim() || undefined,
        clear_api_key: clearApiKey,
        default_model: defaultModel.trim(),
        models,
        enabled,
      });
      setApiKeyInput("");
      setClearApiKey(false);
      await loadConfigs();
      onChanged();
      ui.success(dict.modelCfgSaved);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  async function handleDelete() {
    if (!currentCfg) return;
    const ok = await ui.confirm({
      title: dict.modelCfgDeleteConfirmTitle,
      message: dict.modelCfgDeleteConfirmMsg,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.deleteExecutorConfig(currentCfg.id);
      await loadConfigs();
      onChanged();
      ui.success(dict.modelCfgDeleted);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  function addCustomModel() {
    const mid = customModelInput.trim();
    if (!mid) return;
    if (!models.includes(mid)) {
      setModels((prev) => [mid, ...prev]);
    }
    if (!defaultModel.trim()) {
      setDefaultModel(mid);
    }
    setCustomModelInput("");
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div>
            <h4 style={{ margin: 0 }}>{dict.modelCfgTitle}</h4>
            <div style={{ fontSize: "0.78rem", color: "var(--text-muted)", marginTop: 4 }}>{dict.modelCfgDesc}</div>
          </div>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            <button
              type="button"
              className={`zf-btn ${scope === "user_personal" ? "zf-btn-primary" : ""}`}
              onClick={() => setScope("user_personal")}
            >
              {dict.modelCfgScopePersonal}
            </button>
            <button
              type="button"
              className={`zf-btn ${scope === "project_shared" ? "zf-btn-primary" : ""}`}
              disabled={!activeProjectId}
              onClick={() => setScope("project_shared")}
            >
              {dict.modelCfgScopeProject}
            </button>
            {isAdmin && (
              <button
                type="button"
                className={`zf-btn ${scope === "platform_shared" ? "zf-btn-primary" : ""}`}
                onClick={() => setScope("platform_shared")}
              >
                {dict.modelCfgScopePlatform}
              </button>
            )}
          </div>
        </div>
        <div style={{ fontSize: "0.73rem", color: "var(--text-muted)" }}>{dict.modelCfgScopeHint}</div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "260px 1fr", gap: "0.9rem", alignItems: "start" }}>
        {/* 左栏：全部 Agent 列表 */}
        <aside className="zf-card" style={{ padding: "0.6rem", display: "grid", gap: 4, maxHeight: 620, overflowY: "auto" }}>
          {executors.map((ex) => {
            const active = ex.id === selectedId;
            const scopeCfg = configs.find((c) => {
              if (c.executor_id.toLowerCase() !== ex.id.toLowerCase()) return false;
              if (c.scope !== scope) return false;
              return scope === "project_shared" ? c.project_id === activeProjectId : true;
            });
            return (
              <button
                key={ex.id}
                type="button"
                className={`zf-nav-item ${active ? "is-active" : ""}`}
                style={{ padding: "0.48rem 0.62rem", display: "grid", gap: 2, textAlign: "left" }}
                onClick={() => setSelectedId(ex.id)}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, width: "100%" }}>
                  <span style={{ fontSize: "0.82rem", color: "var(--text-primary)", overflow: "hidden", textOverflow: "ellipsis" }}>
                    {ex.display_name}
                  </span>
                  <span
                    className="zf-badge"
                    style={{
                      fontSize: "0.65rem",
                      padding: "0.06rem 0.4rem",
                      color: scopeCfg || ex.has_api_key ? "var(--status-success)" : "var(--text-muted)",
                    }}
                  >
                    {scopeCfg ? scopeLabel(scopeCfg.scope) : ex.configured ? dict.modelCfgConfigured : dict.modelCfgUnconfigured}
                  </span>
                </div>
                <div style={{ fontSize: "0.7rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
                  {ex.id} · {scopeCfg ? `${scopeCfg.models.length} models` : `${ex.models.length} models`}
                </div>
              </button>
            );
          })}
        </aside>

        {/* 右栏：端点、密钥与模型清单编辑器 */}
        <section className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
            <div>
              <h4 style={{ margin: 0 }}>
                {selectedExec?.display_name || selectedId}{" "}
                <code style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>({selectedId})</code>
              </h4>
              {selectedExec?.description && (
                <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", marginTop: 3 }}>{selectedExec.description}</div>
              )}
            </div>
            <span className="zf-badge">{scopeLabel(scope)}</span>
          </div>

          {loading && <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>Loading…</div>}

          <div style={{ display: "grid", gridTemplateColumns: "230px 1fr", gap: "0.65rem" }}>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>{dict.modelCfgProtocol}</span>
              <select
                className="zf-select"
                value={apiProtocol}
                onChange={(e) => setApiProtocol(e.target.value as ModelApiProtocol)}
              >
                {(Object.keys(PROTOCOL_LABELS) as ModelApiProtocol[]).map((p) => (
                  <option key={p} value={p}>
                    {PROTOCOL_LABELS[p]}
                  </option>
                ))}
              </select>
            </label>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>{dict.modelCfgBaseUrl}</span>
              <input
                className="zf-input"
                placeholder={PROTOCOL_PLACEHOLDERS[apiProtocol]}
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
              />
            </label>
          </div>

          <div style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
              <span>{dict.modelCfgApiKey}</span>
              {currentCfg?.has_api_key && !clearApiKey && (
                <span className="zf-badge" style={{ fontSize: "0.68rem", color: "var(--status-success)" }}>
                  {dict.modelCfgApiKeySaved}: <code>{currentCfg.api_key_preview}</code>
                </span>
              )}
            </div>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
              <input
                className="zf-input"
                type="password"
                style={{ flex: 1, minWidth: 220 }}
                placeholder={dict.modelCfgApiKeyPlaceholder}
                value={apiKeyInput}
                disabled={clearApiKey}
                onChange={(e) => setApiKeyInput(e.target.value)}
              />
              <button
                type="button"
                className="zf-btn"
                disabled={fetching}
                onClick={() => void handleFetchModels()}
              >
                <IconRefresh size={13} />
                {fetching ? dict.modelCfgFetching : dict.modelCfgFetchBtn}
              </button>
            </div>
            {currentCfg?.has_api_key && (
              <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: "0.73rem", color: "var(--text-muted)", marginTop: 2 }}>
                <input
                  type="checkbox"
                  checked={clearApiKey}
                  onChange={(e) => {
                    setClearApiKey(e.target.checked);
                    if (e.target.checked) setApiKeyInput("");
                  }}
                />
                <span>{dict.modelCfgClearKey}</span>
              </label>
            )}
            {fetchHint && (
              <div style={{ fontSize: "0.72rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)", wordBreak: "break-all" }}>
                {fetchHint}
              </div>
            )}
          </div>

          <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
            <span>{dict.modelCfgDefaultModel}</span>
            <input
              className="zf-input"
              list="exec-cfg-model-options"
              placeholder={dict.modelCfgDefaultModelPlaceholder}
              value={defaultModel}
              onChange={(e) => setDefaultModel(e.target.value)}
            />
            <datalist id="exec-cfg-model-options">
              {models.map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>
          </label>

          {/* 已拉取 / 自定义模型管理 */}
          <div style={{ display: "grid", gap: 6, padding: "0.65rem", borderRadius: "var(--radius-md)", background: "var(--surface-row, var(--bg-subtle))", border: "1px solid var(--border-alpha-sm, var(--border-subtle))" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
              <strong style={{ fontSize: "0.8rem" }}>Models ({models.length})</strong>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                <input
                  className="zf-input"
                  style={{ width: 150, padding: "0.24rem 0.45rem", fontSize: "0.74rem" }}
                  placeholder="Filter…"
                  value={modelFilter}
                  onChange={(e) => setModelFilter(e.target.value)}
                />
                <input
                  className="zf-input"
                  style={{ width: 190, padding: "0.24rem 0.45rem", fontSize: "0.74rem" }}
                  placeholder={dict.modelCfgAddCustomPlaceholder}
                  value={customModelInput}
                  onChange={(e) => setCustomModelInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addCustomModel();
                    }
                  }}
                />
                <button type="button" className="zf-btn" style={{ padding: "0.22rem 0.5rem", fontSize: "0.74rem" }} onClick={addCustomModel}>
                  <IconPlus size={12} /> {dict.modelCfgAddBtn}
                </button>
              </div>
            </div>
            {filteredModels.length === 0 ? (
              <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", padding: "0.4rem 0" }}>
                {dict.modelCfgModelsEmpty}
              </div>
            ) : (
              <div style={{ display: "flex", flexWrap: "wrap", gap: 5, maxHeight: 200, overflowY: "auto" }}>
                {filteredModels.map((mid) => {
                  const isDef = mid === defaultModel.trim();
                  return (
                    <span
                      key={mid}
                      className="zf-badge"
                      style={{
                        borderColor: isDef ? "var(--accent-primary)" : "var(--border-subtle)",
                        background: isDef ? "var(--bg-hover)" : "var(--bg-surface)",
                        padding: "0.18rem 0.45rem",
                        fontSize: "0.72rem",
                      }}
                    >
                      <button
                        type="button"
                        style={{ background: "none", border: "none", padding: 0, cursor: "pointer", fontFamily: "var(--font-mono)", fontSize: "0.72rem", color: "var(--text-primary)" }}
                        title={dict.modelCfgSetDefault}
                        onClick={() => setDefaultModel(mid)}
                      >
                        {mid} {isDef ? `· ${dict.modelCfgIsDefault}` : ""}
                      </button>
                      <button
                        type="button"
                        style={{ background: "none", border: "none", padding: 0, cursor: "pointer", color: "var(--text-muted)", display: "inline-flex" }}
                        onClick={() => setModels((prev) => prev.filter((x) => x !== mid))}
                      >
                        <IconX size={11} />
                      </button>
                    </span>
                  );
                })}
              </div>
            )}
          </div>

          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8, paddingTop: 4 }}>
            <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: "0.8rem" }}>
              <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
              <span>{dict.modelCfgEnabled}</span>
            </label>
            <div style={{ display: "flex", gap: 8 }}>
              {currentCfg && (
                <button type="button" className="zf-btn zf-btn-danger" onClick={() => void handleDelete()}>
                  <IconTrash size={13} /> {dict.modelCfgDeleteBtn}
                </button>
              )}
              <button type="button" className="zf-btn zf-btn-primary" disabled={saving} onClick={() => void handleSave()}>
                <IconCheck size={13} /> {saving ? dict.modelCfgSaving : dict.modelCfgSaveBtn}
              </button>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}
