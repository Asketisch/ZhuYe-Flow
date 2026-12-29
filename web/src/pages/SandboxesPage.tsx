import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { SandboxConsoleDrawer } from "../components/sandbox/SandboxConsoleDrawer";
import { SandboxGcModal } from "../components/sandbox/SandboxGcModal";
import { SandboxProfileModal } from "../components/sandbox/SandboxProfileModal";
import { IconPlay, IconRefresh, IconStop, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { SandboxNetworkMode, SandboxRecord } from "../types/flow";
import type { DockerRuntimeInfo, SandboxProfileItem } from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  sandboxes: SandboxRecord[];
  initialSandboxId?: string | null;
  onRefresh: () => void;
  onOpenRun: (runId: string) => void;
}

const STATUS_COLOR: Record<string, string> = {
  ready: "var(--status-success)",
  busy: "var(--status-running)",
  provisioning: "var(--accent-amber)",
  paused: "var(--status-warning)",
  pause_requested: "var(--status-warning)",
  unpause_requested: "var(--status-warning)",
  restart_requested: "var(--status-warning)",
  recreate_requested: "var(--status-warning)",
  stop_requested: "var(--status-warning)",
  reset_requested: "var(--status-warning)",
  destroy_requested: "var(--status-warning)",
  frozen: "var(--status-warning)",
  snapshotted: "var(--accent-amber)",
  detached: "var(--status-muted)",
  freeze_requested: "var(--status-warning)",
  snapshot_requested: "var(--status-warning)",
  wake_requested: "var(--status-running)",
  detach_requested: "var(--status-warning)",
  stopped: "var(--status-muted)",
  destroyed: "var(--status-muted)",
  error: "var(--status-danger)",
};

export function SandboxesPage({
  dict,
  activeProjectId,
  sandboxes,
  initialSandboxId,
  onRefresh,
  onOpenRun,
}: Props) {
  const ui = useUiFeedback();
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [driver, setDriver] = useState("docker");
  const [image, setImage] = useState("zhuye-flow-sandbox:latest");
  const [isolatedWorkspace, setIsolatedWorkspace] = useState(true);
  const [domainsRaw, setDomainsRaw] = useState("");
  const [initCmdsRaw, setInitCmdsRaw] = useState("");
  const [cpuLimit, setCpuLimit] = useState("2.0");
  const [memoryMb, setMemoryMb] = useState("1024");
  const [networkMode, setNetworkMode] = useState<SandboxNetworkMode>("none");
  const [showDestroyed, setShowDestroyed] = useState(true);
  const [consoleSbxId, setConsoleSbxId] = useState<string | null>(initialSandboxId ?? null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const [runtimeInfo, setRuntimeInfo] = useState<DockerRuntimeInfo | null>(null);
  const [tierStats, setTierStats] = useState<Awaited<ReturnType<typeof flowExtApi.getSandboxTierStats>> | null>(null);
  const [profiles, setProfiles] = useState<SandboxProfileItem[]>([]);
  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [gcModalOpen, setGcModalOpen] = useState(false);

  useEffect(() => {
    if (initialSandboxId) setConsoleSbxId(initialSandboxId);
  }, [initialSandboxId]);

  const loadMeta = () => {
    void flowExtApi.getSandboxRuntimeInfo().then(setRuntimeInfo).catch(() => setRuntimeInfo(null));
    void flowExtApi
      .getSandboxTierStats(activeProjectId ?? undefined)
      .then(setTierStats)
      .catch(() => setTierStats(null));
    void flowExtApi
      .listSandboxProfiles(activeProjectId ?? undefined)
      .then((r) => setProfiles(r.items ?? []))
      .catch(() => setProfiles([]));
  };

  useEffect(() => {
    loadMeta();
  }, [activeProjectId]);

  const persistentList = sandboxes.filter((s) => s.mode === "persistent" && s.status !== "destroyed");
  const ephemeralList = sandboxes.filter(
    (s) => s.mode === "ephemeral" && (showDestroyed || s.status !== "destroyed"),
  );

  const hasPendingTransition = sandboxes.some((s) =>
    [
      "provisioning",
      "stop_requested",
      "pause_requested",
      "unpause_requested",
      "restart_requested",
      "recreate_requested",
      "reset_requested",
      "destroy_requested",
      "busy",
    ].includes(s.status),
  );

  useEffect(() => {
    if (!hasPendingTransition) return;
    const t = window.setInterval(() => onRefresh(), 3000);
    return () => window.clearInterval(t);
  }, [hasPendingTransition, onRefresh]);

  function applyProfile(pid: string) {
    const found = profiles.find((p) => p.id === pid);
    if (!found) return;
    setDriver(found.spec_json.driver || "docker");
    if (found.spec_json.image) setImage(found.spec_json.image);
    if (found.spec_json.cpu_limit) setCpuLimit(found.spec_json.cpu_limit);
    if (found.spec_json.memory_mb) setMemoryMb(String(found.spec_json.memory_mb));
    if (found.spec_json.network_mode) setNetworkMode(found.spec_json.network_mode);
    setDomainsRaw((found.spec_json.allowed_domains ?? []).join(", "));
    setInitCmdsRaw((found.spec_json.init_commands ?? []).join("\n"));
  }

  async function handleCreate() {
    if (!key.trim() || !name.trim()) {
      ui.error("请填写常驻沙盒标识 key 与显示名称");
      return;
    }
    try {
      const allowed_domains = domainsRaw.split(",").map((s) => s.trim()).filter(Boolean);
      const init_commands = initCmdsRaw.split("\n").map((s) => s.trim()).filter(Boolean);
      const parsedMem = Number.parseInt(memoryMb, 10);
      const created = await flowApi.createSandbox({
        project_id: activeProjectId,
        key: key.trim(),
        name: name.trim(),
        driver,
        image: image.trim() || null,
        isolated_workspace: isolatedWorkspace,
        allowed_domains,
        init_commands,
        cpu_limit: cpuLimit.trim() || null,
        memory_mb: Number.isFinite(parsedMem) && parsedMem > 0 ? parsedMem : null,
      });
      if (networkMode !== "none" && created?.id) {
        await flowExtApi.patchSandboxConfig(created.id, {
          name: created.name,
          spec: { ...created.spec_json, network_mode: networkMode },
        });
      }
      setKey("");
      setName("");
      setInitCmdsRaw("");
      ui.success("已提交创建常驻沙盒请求，Worker 正在建置环境");
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleAction(
    s: SandboxRecord,
    action: "start" | "stop" | "pause" | "unpause" | "freeze" | "snapshot" | "wake" | "detach" | "restart" | "recreate" | "clone" | "reset" | "delete",
  ) {
    if (action === "delete") {
      const ok = await ui.confirm({
        title: "销毁沙盒",
        message: `确定销毁沙盒「${s.name}」并清理关联工作区？`,
        danger: true,
      });
      if (!ok) return;
    }
    setBusyId(s.id);
    try {
      if (action === "start") await flowApi.startSandbox(s.id);
      else if (action === "stop") await flowApi.stopSandbox(s.id);
      else if (action === "pause") await flowExtApi.pauseSandbox(s.id);
      else if (action === "unpause") await flowExtApi.unpauseSandbox(s.id);
      else if (action === "freeze") await flowExtApi.freezeSandbox(s.id);
      else if (action === "snapshot") await flowExtApi.snapshotSandbox(s.id);
      else if (action === "wake") await flowExtApi.wakeSandbox(s.id);
      else if (action === "detach") await flowExtApi.detachSandbox(s.id);
      else if (action === "restart") await flowExtApi.restartSandbox(s.id);
      else if (action === "recreate") await flowExtApi.recreateSandbox(s.id);
      else if (action === "clone") await flowExtApi.cloneSandbox(s.id);
      else if (action === "reset") await flowApi.resetSandbox(s.id);
      else await flowApi.deleteSandbox(s.id);
      if (action === "delete" && consoleSbxId === s.id) setConsoleSbxId(null);
      ui.success(`沙盒已提交 ${action} 指令`);
      loadMeta();
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  }

  const inspectingSandbox = sandboxes.find((s) => s.id === consoleSbxId) || null;

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      {/* Docker 运行时探针状态栏 */}
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", fontSize: "0.82rem" }}>
          <span
            className="zf-badge"
            style={{
              color: runtimeInfo?.available ? "var(--status-success)" : "var(--status-danger)",
              borderColor: runtimeInfo?.available ? "var(--status-success)" : "var(--status-danger)",
            }}
          >
            {runtimeInfo?.available ? dict.sandboxRuntimeOnline : dict.sandboxRuntimeOffline}
          </span>
          {runtimeInfo?.version && <span>Docker {runtimeInfo.version}</span>}
          {runtimeInfo?.storage_driver && <span style={{ color: "var(--text-muted)" }}>driver: {runtimeInfo.storage_driver}</span>}
          {runtimeInfo && (
            <span style={{ color: "var(--text-muted)" }}>
              托管容器: {runtimeInfo.managed_container_count} · 默认镜像:{" "}
              {runtimeInfo.default_image} ({runtimeInfo.default_image_present ? "就绪" : "缺失"})
            </span>
          )}
          {runtimeInfo?.error && <span style={{ color: "var(--status-danger)" }}>{runtimeInfo.error}</span>}
        </div>
        <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
          <button className="zf-btn" onClick={() => setProfileModalOpen(true)}>{dict.sandboxProfilesBtn} ({profiles.length})</button>
          <button className="zf-btn" onClick={() => setGcModalOpen(true)}>{dict.sandboxGcBtn}</button>
          <button className="zf-btn" onClick={() => { loadMeta(); onRefresh(); }}><IconRefresh size={13} /> {dict.refresh}</button>
        </div>
      </div>

      {tierStats && (
        <div className="zf-card" style={{ display: "flex", gap: "1rem", alignItems: "center", flexWrap: "wrap", fontSize: "0.79rem" }}>
          <strong>四级快照水位：</strong>
          <span className="zf-badge">Hot: {tierStats.counts.hot_count}</span>
          <span className="zf-badge">Frozen: {tierStats.counts.frozen_count}</span>
          <span className="zf-badge">Snapshot: {tierStats.counts.snapshot_count}</span>
          <span className="zf-badge">Detached: {tierStats.counts.detached_count}</span>
          <span style={{ color: "var(--text-muted)" }}>
            RAM: {tierStats.headroom.available_ram_mb}/{tierStats.headroom.total_ram_mb} MB ({Math.round(tierStats.headroom.used_ratio * 100)}%)
          </span>
          <span className="zf-badge">
            gVisor/runsc: {tierStats.headroom.runsc_available ? "可用" : "降级 docker_warm_commit"}
          </span>
          <span className="zf-badge">
            zswap: {tierStats.headroom.zswap_available ? "已启用" : "未启用"}
          </span>
          {tierStats.counts.avg_wake_latency_ms > 0 && (
            <span style={{ color: "var(--text-muted)" }}>
              均唤醒: {Math.round(tierStats.counts.avg_wake_latency_ms)}ms
            </span>
          )}
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: "340px 1fr", gap: "1rem", alignItems: "start" }}>
        {/* 创建常驻沙盒 */}
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <div style={{ fontWeight: 700, fontSize: "0.95rem" }}>新建 {dict.sandboxPersistent}</div>
          {profiles.length > 0 && (
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>套用环境模板</span>
              <select className="zf-select" defaultValue="" onChange={(e) => applyProfile(e.target.value)}>
                <option value="">-- 自定义配置 --</option>
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>{p.name} ({p.key})</option>
                ))}
              </select>
            </label>
          )}
          <input className="zf-input" placeholder="唯一标识 key (e.g. rust-ci)" value={key} onChange={(e) => setKey(e.target.value)} />
          <input className="zf-input" placeholder="显示名称" value={name} onChange={(e) => setName(e.target.value)} />
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <select className="zf-select" value={driver} onChange={(e) => setDriver(e.target.value)}>
              <option value="docker">docker</option>
              <option value="gvisor">gvisor (runsc / warm commit)</option>
              <option value="auto">auto</option>
              <option value="os_sandbox">os_sandbox</option>
              <option value="cow">cow</option>
              <option value="passthrough">passthrough</option>
            </select>
            <select className="zf-select" value={networkMode} onChange={(e) => setNetworkMode(e.target.value as SandboxNetworkMode)}>
              <option value="none">none（断网）</option>
              <option value="allowlist">allowlist（代理）</option>
              <option value="bridge">bridge</option>
              <option value="host">host</option>
            </select>
          </div>
          <input className="zf-input" placeholder="Docker 镜像" value={image} onChange={(e) => setImage(e.target.value)} />
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <input className="zf-input" placeholder="CPU 配额" value={cpuLimit} onChange={(e) => setCpuLimit(e.target.value)} />
            <input className="zf-input" placeholder="内存 MB" value={memoryMb} onChange={(e) => setMemoryMb(e.target.value)} />
          </div>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.78rem" }}>
            <input type="checkbox" checked={isolatedWorkspace} onChange={(e) => setIsolatedWorkspace(e.target.checked)} />
            独立隔离工作区 (isolated_workspace)
          </label>
          <input className="zf-input" placeholder="允许出站域名（逗号分隔）" value={domainsRaw} onChange={(e) => setDomainsRaw(e.target.value)} />
          <textarea className="zf-textarea" rows={3} placeholder="初始化命令（每行一条）" value={initCmdsRaw} onChange={(e) => setInitCmdsRaw(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={() => void handleCreate()}>
            创建并建置常驻沙盒
          </button>
        </div>

        {/* 右侧容器列表 */}
        <div style={{ display: "grid", gap: "1rem", minWidth: 0 }}>
          <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <strong style={{ fontSize: "0.95rem" }}>{dict.sandboxPersistent}（{persistentList.length}）</strong>
            {persistentList.length === 0 ? (
              <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>
                当前暂无常驻沙盒。常驻沙盒可跨多次 Run 持久化保留源码、依赖缓存与容器环境。
              </div>
            ) : (
              persistentList.map((s) => (
                <div
                  key={s.id}
                  style={{
                    padding: "0.7rem",
                    border: consoleSbxId === s.id ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
                    borderRadius: "var(--radius-md)",
                    display: "grid",
                    gap: "0.42rem",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                      <strong>{s.name}</strong>
                      <span className="zf-badge">{s.key}</span>
                      <span className="zf-badge">{s.driver}</span>
                      <span className="zf-badge">{s.spec_json.network_mode ?? "none"}</span>
                      <span className="zf-badge" style={{ color: STATUS_COLOR[s.status] || "var(--text-muted)", borderColor: STATUS_COLOR[s.status] }}>
                        {s.status}
                      </span>
                    </div>
                    <div style={{ display: "flex", gap: "0.3rem", flexWrap: "wrap" }}>
                      <button
                        className={`zf-btn ${consoleSbxId === s.id ? "zf-btn-primary" : ""}`}
                        onClick={() => setConsoleSbxId(consoleSbxId === s.id ? null : s.id)}
                      >
                        {dict.sandboxConsoleTitle}
                      </button>
                      {s.status === "stopped" && (
                        <button className="zf-btn zf-btn-primary" disabled={busyId === s.id} onClick={() => void handleAction(s, "start")}>
                          <IconPlay size={12} /> 启动
                        </button>
                      )}
                      {(s.status === "paused" || s.status === "frozen" || s.status === "snapshotted" || s.status === "detached") && (
                        <button className="zf-btn zf-btn-primary" disabled={busyId === s.id} onClick={() => void handleAction(s, s.status === "paused" ? "unpause" : "wake")}>
                          {s.status === "paused" ? dict.sandboxUnpause : "唤醒"}
                        </button>
                      )}
                      {(s.status === "ready" || s.status === "busy") && (
                        <>
                          <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "freeze")}>冻结</button>
                          <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "snapshot")}>快照</button>
                          <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "pause")}>{dict.sandboxPause}</button>
                          <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "stop")}><IconStop size={12} /> 停止</button>
                        </>
                      )}
                      {(s.status === "frozen" || s.status === "snapshotted") && (
                        <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "detach")}>分离</button>
                      )}
                      <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "restart")}>{dict.sandboxRestart}</button>
                      <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "recreate")}>{dict.sandboxRecreate}</button>
                      <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "clone")}>{dict.sandboxClone}</button>
                      <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "reset")}>重置</button>
                      <button className="zf-btn zf-btn-danger" disabled={busyId === s.id} onClick={() => void handleAction(s, "delete")}>
                        <IconTrash size={12} /> 销毁
                      </button>
                    </div>
                  </div>
                  <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", display: "flex", gap: "0.7rem", flexWrap: "wrap", fontFamily: "var(--font-mono)" }}>
                    {s.image && <span>img: {s.image}</span>}
                    {s.container_name && <span>ctn: {s.container_name}</span>}
                    {s.container_id && <span>cid: {s.container_id.slice(0, 12)}</span>}
                    {s.worker_id && <span>worker: {s.worker_id}</span>}
                    {s.spec_json.cpu_limit && <span>cpu: {s.spec_json.cpu_limit}</span>}
                    {s.spec_json.memory_mb && <span>mem: {s.spec_json.memory_mb}MB</span>}
                    {s.last_used_at && <span>last: {new Date(s.last_used_at).toLocaleString()}</span>}
                    {s.active_run_id && (
                      <button className="zf-btn" style={{ padding: "0.08rem 0.4rem", fontSize: "0.71rem" }} onClick={() => onOpenRun(s.active_run_id!)}>
                        Run {s.active_run_id.slice(0, 8)}
                      </button>
                    )}
                  </div>
                  {s.last_error && <div style={{ fontSize: "0.76rem", color: "var(--status-danger)" }}>异常: {s.last_error}</div>}
                </div>
              ))
            )}
          </div>

          <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: "0.95rem" }}>{dict.sandboxEphemeral}追踪（{ephemeralList.length}）</strong>
              <label style={{ fontSize: "0.78rem", display: "flex", gap: 6, alignItems: "center" }}>
                <input type="checkbox" checked={showDestroyed} onChange={(e) => setShowDestroyed(e.target.checked)} />
                显示已销毁历史
              </label>
            </div>
            {ephemeralList.length === 0 ? (
              <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>暂无即用即销毁沙盒记录。</div>
            ) : (
              <div style={{ display: "grid", gap: 6, maxHeight: 320, overflowY: "auto" }}>
                {ephemeralList.map((s) => (
                  <div
                    key={s.id}
                    style={{
                      padding: "0.5rem 0.65rem",
                      border: "1px solid var(--border-subtle)",
                      borderRadius: 6,
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 8,
                      flexWrap: "wrap",
                      fontSize: "0.77rem",
                    }}
                  >
                    <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                      <strong>{s.name}</strong>
                      <span className="zf-badge">{s.driver}</span>
                      <span className="zf-badge" style={{ color: STATUS_COLOR[s.status] || "var(--text-muted)" }}>{s.status}</span>
                      {s.container_id && <code style={{ fontFamily: "var(--font-mono)", fontSize: "0.71rem" }}>{s.container_id.slice(0, 12)}</code>}
                      {s.worker_id && <span style={{ color: "var(--text-muted)" }}>{s.worker_id}</span>}
                    </div>
                    <div style={{ display: "flex", gap: 4 }}>
                      {s.status !== "destroyed" && (
                        <button className="zf-btn" style={{ padding: "0.15rem 0.45rem", fontSize: "0.72rem" }} onClick={() => setConsoleSbxId(s.id)}>
                          控制台
                        </button>
                      )}
                      {s.bound_run_id && (
                        <button className="zf-btn" style={{ padding: "0.15rem 0.45rem", fontSize: "0.72rem" }} onClick={() => onOpenRun(s.bound_run_id!)}>
                          Run {s.bound_run_id.slice(0, 8)}
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>

      {inspectingSandbox && (
        <SandboxConsoleDrawer
          dict={dict}
          sandbox={inspectingSandbox}
          onClose={() => setConsoleSbxId(null)}
          onRefresh={onRefresh}
        />
      )}

      {profileModalOpen && (
        <SandboxProfileModal
          projectId={activeProjectId}
          profiles={profiles}
          onClose={() => setProfileModalOpen(false)}
          onChanged={loadMeta}
        />
      )}

      {gcModalOpen && (
        <SandboxGcModal
          onClose={() => setGcModalOpen(false)}
          onCleaned={() => {
            onRefresh();
            loadMeta();
          }}
        />
      )}
    </div>
  );
}
