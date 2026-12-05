import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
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
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [driver, setDriver] = useState("auto");
  const [image, setImage] = useState("zhuye-flow-sandbox:latest");
  const [domainsRaw, setDomainsRaw] = useState("");
  const [initCmdsRaw, setInitCmdsRaw] = useState("");
  const [cpuLimit, setCpuLimit] = useState("2.0");
  const [memoryMb, setMemoryMb] = useState("1024");
  const [showDestroyed, setShowDestroyed] = useState(true);
  const [inspectSbxId, setInspectSbxId] = useState<string | null>(null);
  const [msg, setMsg] = useState<string | null>(null);

  const persistentList = sandboxes.filter((s) => s.mode === "persistent" && s.status !== "destroyed");
  const ephemeralList = sandboxes.filter(
    (s) => s.mode === "ephemeral" && (showDestroyed || s.status !== "destroyed"),
  );

  const hasPendingTransition = sandboxes.some((s) =>
    ["provisioning", "stop_requested", "reset_requested", "destroy_requested", "busy"].includes(s.status),
  );

  useEffect(() => {
    if (!hasPendingTransition) return;
    const t = setInterval(() => onRefresh(), 3000);
    return () => clearInterval(t);
  }, [hasPendingTransition, onRefresh]);

  async function handleCreate() {
    if (!key.trim() || !name.trim()) {
      setMsg("请填写常驻沙盒标识 key 与显示名称");
      return;
    }
    setMsg(null);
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
        allowed_domains,
        init_commands,
        cpu_limit: cpuLimit.trim() || null,
        memory_mb: Number.isFinite(parsedMem) && parsedMem > 0 ? parsedMem : null,
      });
      setKey("");
      setName("");
      setInitCmdsRaw("");
      setMsg("已提交创建常驻沙盒请求，Worker 正在建置环境");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleAction(id: string, action: "start" | "stop" | "reset" | "delete") {
    setMsg(null);
    try {
      if (action === "start") await flowApi.startSandbox(id);
      else if (action === "stop") await flowApi.stopSandbox(id);
      else if (action === "reset") await flowApi.resetSandbox(id);
      else await flowApi.deleteSandbox(id);
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: "0.75rem" }}>
        <div>
          <strong style={{ fontSize: "1.02rem" }}>双模式沙盒环境中心</strong>
          <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", marginTop: 2 }}>
            支持「{dict.sandboxPersistent}」（跨 Run 保留仓库、缓存与容器）与「{dict.sandboxEphemeral}」（单次 Run 隔离执行，终态自动销毁回收）。
          </div>
        </div>
        <button className="zf-btn" onClick={onRefresh}>刷新状态</button>
      </div>

      {msg && (
        <div className="zf-card" style={{ borderColor: "var(--accent-amber)", color: "var(--accent-amber)", fontSize: "0.85rem" }}>
          {msg}
        </div>
      )}

      <section className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h3 style={{ margin: 0 }}>新建{dict.sandboxPersistent}</h3>
          <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>
            当前项目 {activeProjectId ? activeProjectId.slice(0, 8) : "全局平台"}
          </span>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(170px, 1fr))", gap: "0.55rem" }}>
          <input
            className="zf-input"
            placeholder="沙盒 key (如 backend-dev)"
            value={key}
            onChange={(e) => setKey(e.target.value)}
          />
          <input
            className="zf-input"
            placeholder="显示名称 (如 后端常驻沙盒)"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <select className="zf-select" value={driver} onChange={(e) => setDriver(e.target.value)}>
            <option value="auto">驱动: 自动选择 (auto)</option>
            <option value="docker">驱动: Docker 容器隔离</option>
            <option value="os_sandbox">驱动: OS 内核沙箱</option>
            <option value="cow">驱动: CoW 写时复制</option>
            <option value="passthrough">驱动: 直通工作区</option>
          </select>
          <input
            className="zf-input"
            placeholder="容器镜像 (Docker 模式)"
            value={image}
            onChange={(e) => setImage(e.target.value)}
          />
          <input
            className="zf-input"
            placeholder="CPU 限制 (如 2.0)"
            value={cpuLimit}
            onChange={(e) => setCpuLimit(e.target.value)}
          />
          <input
            className="zf-input"
            placeholder="内存 MB (如 1024)"
            value={memoryMb}
            onChange={(e) => setMemoryMb(e.target.value)}
          />
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr auto", gap: "0.55rem", alignItems: "start" }}>
          <input
            className="zf-input"
            placeholder="允许网络域名白名单（逗号分隔，留空表示断网隔离）"
            value={domainsRaw}
            onChange={(e) => setDomainsRaw(e.target.value)}
          />
          <textarea
            className="zf-textarea"
            rows={2}
            placeholder="初始化命令（每行一条，首次建置或重置时执行）"
            value={initCmdsRaw}
            onChange={(e) => setInitCmdsRaw(e.target.value)}
          />
          <button className="zf-btn zf-btn-primary" onClick={handleCreate}>
            创建常驻沙盒
          </button>
        </div>
      </section>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem", alignItems: "start" }}>
        <section className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>{dict.sandboxPersistent}列表 ({persistentList.length})</h3>
            <span style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>跨 Run 持久化保留</span>
          </div>
          {persistentList.length === 0 && (
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
              暂无常驻沙盒，可在上方创建或在工作流中配置 `mode = "persistent"` 自动生成。
            </div>
          )}
          {persistentList.map((sbx) => {
            const color = STATUS_COLOR[sbx.status] || "var(--text-muted)";
            const busy = sbx.status === "busy";
            return (
              <div
                key={sbx.id}
                style={{
                  padding: "0.7rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  display: "grid",
                  gap: "0.4rem",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                  <div>
                    <strong>{sbx.name}</strong>{" "}
                    <span className="zf-badge">#{sbx.key}</span>{" "}
                    <span className="zf-badge">{sbx.driver}</span>
                  </div>
                  <span className="zf-badge" style={{ color, borderColor: color }}>{sbx.status}</span>
                </div>
                <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", wordBreak: "break-all" }}>
                  工作区: {sbx.workspace_path || "等待 Worker 分配"}
                  {sbx.container_name ? ` · 容器: ${sbx.container_name}` : ""}
                  {sbx.image ? ` · 镜像: ${sbx.image}` : ""}
                </div>
                {sbx.last_error && (
                  <div style={{ fontSize: "0.76rem", color: "var(--status-danger)" }}>
                    错误: {sbx.last_error}
                  </div>
                )}
                <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
                  {sbx.status === "stopped" || sbx.status === "error" ? (
                    <button className="zf-btn" disabled={busy} onClick={() => handleAction(sbx.id, "start")}>
                      启动
                    </button>
                  ) : (
                    <button className="zf-btn" disabled={busy} onClick={() => handleAction(sbx.id, "stop")}>
                      停止
                    </button>
                  )}
                  <button className="zf-btn" disabled={busy} onClick={() => handleAction(sbx.id, "reset")}>
                    重置环境
                  </button>
                  <button
                    className={`zf-btn ${inspectSbxId === sbx.id ? "zf-btn-primary" : ""}`}
                    onClick={() => setInspectSbxId((cur) => (cur === sbx.id ? null : sbx.id))}
                  >
                    {inspectSbxId === sbx.id ? "收起工作区" : "文件 & 终端"}
                  </button>
                  <button className="zf-btn zf-btn-danger" onClick={() => handleAction(sbx.id, "delete")}>
                    销毁
                  </button>
                  {sbx.active_run_id && (
                    <button className="zf-btn" onClick={() => onOpenRun(sbx.active_run_id!)}>
                      查看占用 Run #{sbx.active_run_id.slice(0, 8)}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </section>

        <section className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>{dict.sandboxEphemeral}记录 ({ephemeralList.length})</h3>
            <label style={{ fontSize: "0.78rem", color: "var(--text-muted)", display: "flex", gap: 6, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={showDestroyed}
                onChange={(e) => setShowDestroyed(e.target.checked)}
              />
              显示已销毁记录
            </label>
          </div>
          {ephemeralList.length === 0 && (
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
              暂无即用即销毁沙盒记录；触发默认工作流后将自动创建并在终态后销毁回收。
            </div>
          )}
          {ephemeralList.map((sbx) => {
            const color = STATUS_COLOR[sbx.status] || "var(--text-muted)";
            return (
              <div
                key={sbx.id}
                style={{
                  padding: "0.7rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  opacity: sbx.status === "destroyed" ? 0.72 : 1,
                  display: "grid",
                  gap: "0.35rem",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                  <div>
                    <strong>{sbx.name}</strong> <span className="zf-badge">{sbx.driver}</span>
                  </div>
                  <span className="zf-badge" style={{ color, borderColor: color }}>{sbx.status}</span>
                </div>
                <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", wordBreak: "break-all" }}>
                  工作区: {sbx.workspace_path || "-"}
                  {sbx.container_name ? ` · 容器: ${sbx.container_name}` : ""}
                  {sbx.source_sandbox_id ? ` · 种子 CoW 派生` : ""}
                </div>
                <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
                  创建于 {sbx.created_at.slice(0, 19)}
                  {sbx.destroyed_at ? ` · 自动销毁于 ${sbx.destroyed_at.slice(0, 19)}` : ""}
                </div>
                <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
                  {sbx.bound_run_id && (
                    <button className="zf-btn" onClick={() => onOpenRun(sbx.bound_run_id!)}>
                      关联 Run #{sbx.bound_run_id.slice(0, 8)}
                    </button>
                  )}
                  {sbx.status !== "destroyed" && (
                    <button className="zf-btn zf-btn-danger" onClick={() => handleAction(sbx.id, "delete")}>
                      强制销毁
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </section>
      </div>

      {inspectSbxId && (
        <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>常驻沙盒交互式工作区与终端 · #{inspectSbxId.slice(0, 8)}</strong>
            <button className="zf-btn" onClick={() => setInspectSbxId(null)}>关闭</button>
          </div>
          <WorkspacePane kind="sandbox" targetId={inspectSbxId} />
        </section>
      )}
    </div>
  );
}
