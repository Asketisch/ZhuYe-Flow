import { useEffect, useState } from "react";
import { fetchSseStream } from "../../api/client";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type { SandboxNetworkMode, SandboxRecord, SandboxSpec } from "../../types/flow";
import type { SandboxEventItem, SandboxLogChunk, SandboxRuntimeMeta } from "../../types/flowExt";
import { useUiFeedback } from "../ui/ToastProvider";
import { WorkspacePane } from "../WorkspacePane";
import { SandboxStatsPanel } from "./SandboxStatsPanel";
import { SandboxTerminal } from "./SandboxTerminal";

interface Props {
  dict: I18nDict;
  sandbox: SandboxRecord;
  onClose: () => void;
  onRefresh: () => void;
}

type ConsoleTab = "inspect" | "logs" | "stats" | "terminal" | "events" | "config" | "ide";

export function SandboxConsoleDrawer({ dict, sandbox, onClose, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [tab, setTab] = useState<ConsoleTab>("inspect");
  const [meta, setMeta] = useState<SandboxRuntimeMeta | null>(null);
  const [expectedHash, setExpectedHash] = useState<string>("");
  const [events, setEvents] = useState<SandboxEventItem[]>([]);
  const [logs, setLogs] = useState<SandboxLogChunk[]>([]);
  const [logFilter, setLogFilter] = useState("");
  const [followLogs, setFollowLogs] = useState(true);

  const [specDraft, setSpecDraft] = useState<SandboxSpec>(sandbox.spec_json);
  const [domainsRaw, setDomainsRaw] = useState((sandbox.spec_json.allowed_domains ?? []).join(", "));
  const [initRaw, setInitRaw] = useState((sandbox.spec_json.init_commands ?? []).join("\n"));
  const [envPlainRaw, setEnvPlainRaw] = useState(
    Object.entries(sandbox.spec_json.env?.plain ?? {}).map(([k, v]) => `${k}=${v}`).join("\n"),
  );
  const [saving, setSaving] = useState(false);

  async function loadInspectAndEvents() {
    try {
      const [ins, ev] = await Promise.all([
        flowExtApi.getSandboxInspect(sandbox.id),
        flowExtApi.listSandboxEvents(sandbox.id, 100),
      ]);
      setMeta(ins.meta ?? null);
      setExpectedHash(ins.expected_spec_hash);
      setEvents(ev.items ?? []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    setSpecDraft(sandbox.spec_json);
    setDomainsRaw((sandbox.spec_json.allowed_domains ?? []).join(", "));
    setInitRaw((sandbox.spec_json.init_commands ?? []).join("\n"));
    setEnvPlainRaw(Object.entries(sandbox.spec_json.env?.plain ?? {}).map(([k, v]) => `${k}=${v}`).join("\n"));
    void loadInspectAndEvents();
  }, [sandbox.id]);

  useEffect(() => {
    if (tab !== "logs") return;
    void flowExtApi.getSandboxLogs(sandbox.id, 200, true).then((r) => setLogs(r.items ?? [])).catch(() => {});
    if (!followLogs) return;
    const ctrl = new AbortController();
    void fetchSseStream(flowExtApi.sandboxConsoleSsePath(sandbox.id, "logs"), {
      signal: ctrl.signal,
      onEvent: (name, data) => {
        if (name !== "frames" || !Array.isArray(data)) return;
        const incoming = (data as Array<{ direction?: string; data?: string }>).map((f) => ({
          stream: f.direction ?? "stdout",
          line: f.data ?? "",
        }));
        setLogs((prev) => [...prev.slice(-800), ...incoming]);
      },
    });
    return () => ctrl.abort();
  }, [tab, sandbox.id, followLogs]);

  const snap = meta?.runtime_snapshot ?? null;
  const drifted = Boolean(snap?.spec_hash && expectedHash && snap.spec_hash !== expectedHash);

  async function saveConfig() {
    setSaving(true);
    try {
      const plain: Record<string, string> = {};
      for (const line of envPlainRaw.split("\n")) {
        const idx = line.indexOf("=");
        if (idx > 0) {
          plain[line.slice(0, idx).trim()] = line.slice(idx + 1).trim();
        }
      }
      const nextSpec: SandboxSpec = {
        ...specDraft,
        allowed_domains: domainsRaw.split(",").map((s) => s.trim()).filter(Boolean),
        init_commands: initRaw.split("\n").map((s) => s.trim()).filter(Boolean),
        env: {
          ...specDraft.env,
          plain,
        },
      };
      const res = await flowExtApi.patchSandboxConfig(sandbox.id, { name: sandbox.name, spec: nextSpec });
      ui.success(res.drifted ? "配置已保存（存在漂移，请点击重建容器生效）" : "配置已保存");
      await loadInspectAndEvents();
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  async function triggerRecreate() {
    try {
      await flowExtApi.recreateSandbox(sandbox.id);
      ui.success("已提交容器重建指令");
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  const visibleLogs = logFilter.trim()
    ? logs.filter((l) => l.line.toLowerCase().includes(logFilter.trim().toLowerCase()))
    : logs;

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.75rem", borderColor: "var(--accent-amber)" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div>
          <strong>{dict.sandboxConsoleTitle}: {sandbox.name}</strong>{" "}
          <span className="zf-badge">{sandbox.driver}</span>{" "}
          <span className="zf-badge">{sandbox.status}</span>{" "}
          {sandbox.container_name && <span className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>{sandbox.container_name}</span>}
        </div>
        <button className="zf-btn" onClick={onClose}>{dict.close}</button>
      </div>

      {drifted && (
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 8,
            padding: "0.5rem 0.75rem",
            borderRadius: "var(--radius-sm)",
            border: "1px solid var(--status-warning)",
            background: "var(--status-warning-soft)",
            fontSize: "0.8rem",
          }}
        >
          <span>{dict.sandboxDriftBanner}</span>
          <button className="zf-btn zf-btn-primary" onClick={() => void triggerRecreate()}>
            {dict.sandboxRecreate}
          </button>
        </div>
      )}

      <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
        {([
          ["inspect", dict.sandboxInspectTab],
          ["logs", dict.sandboxLogsTab],
          ["stats", dict.sandboxStatsTab],
          ["terminal", dict.sandboxTerminalTab],
          ["events", `${dict.sandboxEventsTab} (${events.length})`],
          ["config", dict.sandboxConfigTab],
          ["ide", "IDE"],
        ] as const).map(([k, label]) => (
          <button key={k} className={`zf-btn ${tab === k ? "zf-btn-primary" : ""}`} onClick={() => setTab(k)}>
            {label}
          </button>
        ))}
      </div>

      {tab === "inspect" && (
        <div style={{ display: "grid", gap: "0.6rem", fontSize: "0.8rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))", gap: "0.5rem" }}>
            <div className="zf-card" style={{ padding: "0.5rem" }}>
              <div style={{ color: "var(--text-muted)", fontSize: "0.72rem" }}>Container ID</div>
              <code style={{ fontFamily: "var(--font-mono)", fontSize: "0.74rem" }}>{sandbox.container_id?.slice(0, 16) ?? "-"}</code>
            </div>
            <div className="zf-card" style={{ padding: "0.5rem" }}>
              <div style={{ color: "var(--text-muted)", fontSize: "0.72rem" }}>Health / Restarts</div>
              <strong>{meta?.health_status ?? "unknown"} / {snap?.restart_count ?? 0}</strong>
            </div>
            <div className="zf-card" style={{ padding: "0.5rem" }}>
              <div style={{ color: "var(--text-muted)", fontSize: "0.72rem" }}>Worker / User</div>
              <span style={{ fontFamily: "var(--font-mono)", fontSize: "0.74rem" }}>{sandbox.worker_id ?? "-"} / {snap?.user ?? sandbox.spec_json.security?.user ?? "1000:1000"}</span>
            </div>
            <div className="zf-card" style={{ padding: "0.5rem" }}>
              <div style={{ color: "var(--text-muted)", fontSize: "0.72rem" }}>Network / SpecHash</div>
              <span style={{ fontFamily: "var(--font-mono)", fontSize: "0.74rem" }}>
                {snap?.network_mode ?? sandbox.spec_json.network_mode ?? "none"} · {expectedHash.slice(0, 8)}
              </span>
            </div>
          </div>
          <pre style={{ margin: 0, fontSize: "0.73rem", fontFamily: "var(--font-mono)", background: "var(--bg-canvas)", padding: "0.6rem", borderRadius: "var(--radius-sm)", maxHeight: 300, overflow: "auto" }}>
            {JSON.stringify(snap ?? sandbox.spec_json, null, 2)}
          </pre>
        </div>
      )}

      {tab === "logs" && (
        <div style={{ display: "grid", gap: "0.5rem" }}>
          <div style={{ display: "flex", gap: "0.45rem", alignItems: "center", flexWrap: "wrap" }}>
            <input className="zf-input" style={{ maxWidth: 260 }} placeholder="关键字过滤日志…" value={logFilter} onChange={(e) => setLogFilter(e.target.value)} />
            <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem" }}>
              <input type="checkbox" checked={followLogs} onChange={(e) => setFollowLogs(e.target.checked)} />
              实时 follow
            </label>
            <button
              className="zf-btn"
              onClick={() =>
                void flowExtApi
                  .getSandboxLogs(sandbox.id, 300, true)
                  .then((r) => setLogs(r.items ?? []))
                  .catch((e) => ui.error(e instanceof Error ? e.message : String(e)))
              }
            >
              拉取最新 300 行
            </button>
          </div>
          <div style={{ background: "var(--bg-terminal)", color: "var(--text-terminal)", border: "1px solid var(--border-subtle)", borderRadius: 6, padding: "0.55rem", fontFamily: "var(--font-mono)", fontSize: "0.73rem", height: 340, overflowY: "auto", whiteSpace: "pre-wrap" }}>
            {visibleLogs.length === 0 ? (
              <div style={{ color: "var(--text-muted)" }}>暂无容器日志。</div>
            ) : (
              visibleLogs.map((l, idx) => (
                <div key={idx} style={{ color: l.stream === "stderr" ? "var(--status-danger)" : "var(--text-terminal)" }}>
                  {l.line}
                </div>
              ))
            )}
          </div>
        </div>
      )}

      {tab === "stats" && <SandboxStatsPanel sandboxId={sandbox.id} />}
      {tab === "terminal" && <SandboxTerminal sandboxId={sandbox.id} />}

      {tab === "events" && (
        <div style={{ display: "grid", gap: 4, maxHeight: 340, overflowY: "auto", fontSize: "0.76rem" }}>
          {events.length === 0 ? (
            <div style={{ color: "var(--text-muted)" }}>暂无容器生命周期审计事件。</div>
          ) : (
            events.map((ev) => (
              <div key={ev.id} style={{ padding: "0.4rem 0.55rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", gap: 8 }}>
                <div>
                  <span className="zf-badge" style={{ marginRight: 6, color: ev.severity === "error" ? "var(--status-danger)" : "var(--text-muted)" }}>{ev.event_type}</span>
                  <span>{ev.message}</span>
                </div>
                <span style={{ color: "var(--text-muted)", fontFamily: "var(--font-mono)", flexShrink: 0 }}>
                  {new Date(ev.created_at).toLocaleString()}
                </span>
              </div>
            ))
          )}
        </div>
      )}

      {tab === "config" && (
        <div style={{ display: "grid", gap: "0.55rem", fontSize: "0.8rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <label style={{ display: "grid", gap: 3 }}>
              <span>镜像</span>
              <input className="zf-input" value={specDraft.image ?? ""} onChange={(e) => setSpecDraft({ ...specDraft, image: e.target.value })} />
            </label>
            <label style={{ display: "grid", gap: 3 }}>
              <span>网络模式</span>
              <select
                className="zf-select"
                value={specDraft.network_mode ?? "none"}
                onChange={(e) => setSpecDraft({ ...specDraft, network_mode: e.target.value as SandboxNetworkMode })}
              >
                <option value="none">none（断网）</option>
                <option value="allowlist">allowlist（白名单代理）</option>
                <option value="bridge">bridge</option>
                <option value="host">host</option>
              </select>
            </label>
            <label style={{ display: "grid", gap: 3 }}>
              <span>CPU 配额</span>
              <input className="zf-input" value={specDraft.cpu_limit ?? ""} onChange={(e) => setSpecDraft({ ...specDraft, cpu_limit: e.target.value })} />
            </label>
            <label style={{ display: "grid", gap: 3 }}>
              <span>内存限制 (MB)</span>
              <input
                className="zf-input"
                type="number"
                value={specDraft.memory_mb ?? 1024}
                onChange={(e) => setSpecDraft({ ...specDraft, memory_mb: Number.parseInt(e.target.value, 10) || 1024 })}
              />
            </label>
            <label style={{ display: "grid", gap: 3 }}>
              <span>PIDs 上限</span>
              <input
                className="zf-input"
                type="number"
                value={specDraft.pids_limit ?? 256}
                onChange={(e) => setSpecDraft({ ...specDraft, pids_limit: Number.parseInt(e.target.value, 10) || 256 })}
              />
            </label>
            <label style={{ display: "grid", gap: 3 }}>
              <span>非 root 用户</span>
              <input
                className="zf-input"
                value={specDraft.security?.user ?? "1000:1000"}
                onChange={(e) => setSpecDraft({ ...specDraft, security: { ...specDraft.security, user: e.target.value } })}
              />
            </label>
          </div>
          <label style={{ display: "grid", gap: 3 }}>
            <span>出口白名单域名（逗号分隔）</span>
            <input className="zf-input" value={domainsRaw} onChange={(e) => setDomainsRaw(e.target.value)} />
          </label>
          <label style={{ display: "grid", gap: 3 }}>
            <span>非敏感环境变量（每行 KEY=VALUE）</span>
            <textarea className="zf-textarea" rows={3} value={envPlainRaw} onChange={(e) => setEnvPlainRaw(e.target.value)} />
          </label>
          <label style={{ display: "grid", gap: 3 }}>
            <span>初始化命令（每行一条）</span>
            <textarea className="zf-textarea" rows={3} value={initRaw} onChange={(e) => setInitRaw(e.target.value)} />
          </label>
          <div style={{ display: "flex", gap: 8 }}>
            <button className="zf-btn zf-btn-primary" disabled={saving} onClick={() => void saveConfig()}>
              保存配置
            </button>
            <button className="zf-btn" onClick={() => void triggerRecreate()}>
              {dict.sandboxRecreate}
            </button>
          </div>
        </div>
      )}

      {tab === "ide" && <WorkspacePane kind="sandbox" targetId={sandbox.id} />}
    </div>
  );
}
