import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { IconPlay, IconRefresh, IconStop, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import { WorkspacePane } from "../components/WorkspacePane";
import type { I18nDict } from "../i18n/translations";
import type { SandboxRecord } from "../types/flow";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  sandboxes: SandboxRecord[];
  onRefresh: () => void;
  onOpenRun: (runId: string) => void;
}

const STATUS_COLOR: Record<string, string> = {
  ready: "var(--status-success)",
  busy: "var(--status-running)",
  provisioning: "var(--accent-amber)",
  stop_requested: "var(--status-warning)",
  reset_requested: "var(--status-warning)",
  destroy_requested: "var(--status-warning)",
  stopped: "var(--status-muted)",
  destroyed: "var(--status-muted)",
  error: "var(--status-danger)",
};

export function SandboxesPage({ dict, activeProjectId, sandboxes, onRefresh, onOpenRun }: Props) {
  const ui = useUiFeedback();
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [driver, setDriver] = useState("auto");
  const [image, setImage] = useState("zhuye-flow-sandbox:latest");
  const [isolatedWorkspace, setIsolatedWorkspace] = useState(true);
  const [domainsRaw, setDomainsRaw] = useState("");
  const [initCmdsRaw, setInitCmdsRaw] = useState("");
  const [cpuLimit, setCpuLimit] = useState("2.0");
  const [memoryMb, setMemoryMb] = useState("1024");
  const [showDestroyed, setShowDestroyed] = useState(true);
  const [inspectSbxId, setInspectSbxId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const persistentList = sandboxes.filter((s) => s.mode === "persistent" && s.status !== "destroyed");
  const ephemeralList = sandboxes.filter(
    (s) => s.mode === "ephemeral" && (showDestroyed || s.status !== "destroyed"),
  );

  const hasPendingTransition = sandboxes.some((s) =>
    ["provisioning", "stop_requested", "reset_requested", "destroy_requested", "busy"].includes(s.status),
  );

  useEffect(() => {
    if (!hasPendingTransition) return;
    const t = window.setInterval(() => onRefresh(), 3000);
    return () => window.clearInterval(t);
  }, [hasPendingTransition, onRefresh]);

  async function handleCreate() {
    if (!key.trim() || !name.trim()) {
      ui.error("请填写常驻沙盒标识 key 与显示名称");
      return;
    }
    try {
      const allowed_domains = domainsRaw
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const init_commands = initCmdsRaw
        .split("\n")
        .map((s) => s.trim())
        .filter(Boolean);
      const parsedMem = Number.parseInt(memoryMb, 10);
      await flowApi.createSandbox({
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
      setKey("");
      setName("");
      setInitCmdsRaw("");
      ui.success("已提交创建常驻沙盒请求，Worker 正在建置环境");
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleAction(s: SandboxRecord, action: "start" | "stop" | "reset" | "delete") {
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
      else if (action === "reset") await flowApi.resetSandbox(s.id);
      else await flowApi.deleteSandbox(s.id);
      if (action === "delete" && inspectSbxId === s.id) setInspectSbxId(null);
      ui.success(`沙盒已提交 ${action} 指令`);
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusyId(null);
    }
  }

  const inspectingSandbox = sandboxes.find((s) => s.id === inspectSbxId) || null;

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div style={{ display: "grid", gridTemplateColumns: "360px 1fr", gap: "1rem", alignItems: "start" }}>
        {/* 创建常驻沙盒 */}
        <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ fontWeight: 700, fontSize: "0.95rem" }}>新建 {dict.sandboxPersistent}</div>
          <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
            <span>唯一标识 key</span>
            <input className="zf-input" placeholder="e.g. rust-ci-cache" value={key} onChange={(e) => setKey(e.target.value)} />
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
            <span>显示名称</span>
            <input className="zf-input" placeholder="e.g. Rust 编译常驻容器" value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>隔离驱动</span>
              <select className="zf-select" value={driver} onChange={(e) => setDriver(e.target.value)}>
                <option value="auto">auto</option>
                <option value="os_sandbox">os_sandbox</option>
                <option value="docker">docker</option>
                <option value="cow">cow</option>
                <option value="passthrough">passthrough</option>
              </select>
            </label>
            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>Docker 镜像</span>
              <input className="zf-input" value={image} onChange={(e) => setImage(e.target.value)} />
            </label>
          </div>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>CPU 配额</span>
              <input className="zf-input" value={cpuLimit} onChange={(e) => setCpuLimit(e.target.value)} />
            </label>
            <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
              <span>内存限制 (MB)</span>
              <input className="zf-input" value={memoryMb} onChange={(e) => setMemoryMb(e.target.value)} />
            </label>
          </div>
          <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem" }}>
            <input type="checkbox" checked={isolatedWorkspace} onChange={(e) => setIsolatedWorkspace(e.target.checked)} />
            启用独立隔离工作区目录 (isolated_workspace)
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
            <span>允许出站域名白名单</span>
            <input className="zf-input" placeholder="api.github.com, crates.io" value={domainsRaw} onChange={(e) => setDomainsRaw(e.target.value)} />
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
            <span>初始化安装脚本（每行一条）</span>
            <textarea className="zf-textarea" rows={3} placeholder="rustup component add clippy" value={initCmdsRaw} onChange={(e) => setInitCmdsRaw(e.target.value)} />
          </label>
          <button className="zf-btn zf-btn-primary" onClick={() => void handleCreate()}>
            创建并建置常驻沙盒
          </button>
        </div>

        {/* 右侧双模式沙盒监控清单 */}
        <div style={{ display: "grid", gap: "1rem" }}>
          <div className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: "0.95rem" }}>{dict.sandboxPersistent}（{persistentList.length}）</strong>
              <button className="zf-btn" onClick={onRefresh}><IconRefresh size={13} /> 刷新状态</button>
            </div>
            {persistentList.length === 0 ? (
              <div style={{ fontSize: "0.83rem", color: "var(--text-muted)" }}>
                当前暂无常驻沙盒。常驻沙盒可跨多次 Run 持久化保留源码、依赖缓存与容器环境。
              </div>
            ) : (
              persistentList.map((s) => (
                <div
                  key={s.id}
                  style={{
                    padding: "0.75rem",
                    border: inspectSbxId === s.id ? "1px solid var(--accent-amber)" : "1px solid var(--border-subtle)",
                    borderRadius: "var(--radius-md)",
                    display: "grid",
                    gap: "0.45rem",
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <div>
                      <strong>{s.name}</strong>{" "}
                      <span className="zf-badge">{s.key}</span>{" "}
                      <span className="zf-badge">{s.driver}</span>
                      <span className="zf-badge" style={{ marginLeft: 4, color: STATUS_COLOR[s.status] || "var(--text-muted)", borderColor: STATUS_COLOR[s.status] }}>
                        {s.status}
                      </span>
                    </div>
                    <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                      {s.status !== "destroyed" && s.status !== "error" && (
                        <button
                          className={`zf-btn ${inspectSbxId === s.id ? "zf-btn-primary" : ""}`}
                          onClick={() => setInspectSbxId(inspectSbxId === s.id ? null : s.id)}
                        >
                          工作区 IDE
                        </button>
                      )}
                      {s.status === "stopped" && (
                        <button className="zf-btn zf-btn-primary" disabled={busyId === s.id} onClick={() => void handleAction(s, "start")}>
                          <IconPlay size={12} /> 启动
                        </button>
                      )}
                      {(s.status === "ready" || s.status === "busy") && (
                        <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "stop")}>
                          <IconStop size={12} /> 停止
                        </button>
                      )}
                      <button className="zf-btn" disabled={busyId === s.id} onClick={() => void handleAction(s, "reset")}>重置</button>
                      <button className="zf-btn zf-btn-danger" disabled={busyId === s.id} onClick={() => void handleAction(s, "delete")}>
                        <IconTrash size={12} /> 销毁
                      </button>
                    </div>
                  </div>
                  <div style={{ fontSize: "0.77rem", color: "var(--text-muted)", display: "flex", gap: "0.75rem", flexWrap: "wrap" }}>
                    {s.image && <span>镜像: {s.image}</span>}
                    {s.workspace_path && <span>路径: {s.workspace_path}</span>}
                    {s.container_name && <span>容器: {s.container_name}</span>}
                    {s.active_run_id && (
                      <button className="zf-btn" style={{ padding: "0.1rem 0.45rem", fontSize: "0.72rem" }} onClick={() => onOpenRun(s.active_run_id!)}>
                        运行中 Run {s.active_run_id.slice(0, 8)}
                      </button>
                    )}
                  </div>
                  {s.last_error && <div style={{ fontSize: "0.77rem", color: "var(--status-danger)" }}>异常: {s.last_error}</div>}
                </div>
              ))
            )}
          </div>

          <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: "0.95rem" }}>{dict.sandboxEphemeral}追踪（{ephemeralList.length}）</strong>
              <label style={{ fontSize: "0.8rem", display: "flex", gap: 6, alignItems: "center" }}>
                <input type="checkbox" checked={showDestroyed} onChange={(e) => setShowDestroyed(e.target.checked)} />
                显示已销毁历史
              </label>
            </div>
            {ephemeralList.length === 0 ? (
              <div style={{ fontSize: "0.83rem", color: "var(--text-muted)" }}>暂无即用即销毁沙盒运行记录。</div>
            ) : (
              ephemeralList.slice(0, 20).map((s) => (
                <div key={s.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "0.45rem 0", borderBottom: "1px solid var(--border-subtle)", fontSize: "0.82rem", gap: 8, flexWrap: "wrap" }}>
                  <div>
                    <span style={{ fontWeight: 500 }}>{s.name}</span>{" "}
                    <span className="zf-badge">{s.driver}</span>
                    <span className="zf-badge" style={{ marginLeft: 4, color: STATUS_COLOR[s.status] || "var(--text-muted)" }}>
                      {s.status}
                    </span>
                  </div>
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    {s.status !== "destroyed" && (
                      <button className="zf-btn" style={{ padding: "0.2rem 0.5rem", fontSize: "0.75rem" }} onClick={() => setInspectSbxId(inspectSbxId === s.id ? null : s.id)}>
                        查看工作区
                      </button>
                    )}
                    {s.bound_run_id && (
                      <button className="zf-btn" style={{ padding: "0.2rem 0.5rem", fontSize: "0.75rem" }} onClick={() => onOpenRun(s.bound_run_id!)}>
                        关联 Run
                      </button>
                    )}
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
      </div>

      {inspectingSandbox && (
        <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>沙盒工作区巡检 · {inspectingSandbox.name}</strong>
            <button className="zf-btn" onClick={() => setInspectSbxId(null)}>关闭工作区</button>
          </div>
          <WorkspacePane kind="sandbox" targetId={inspectingSandbox.id} />
        </div>
      )}
    </div>
  );
}
