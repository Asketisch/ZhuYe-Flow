import { useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { SandboxNetworkMode, SandboxSpec } from "../../types/flow";
import type { SandboxProfileItem } from "../../types/flowExt";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  projectId: string | null;
  profiles: SandboxProfileItem[];
  onClose: () => void;
  onChanged: () => void;
}

const PRESETS: Array<{ key: string; name: string; image: string; network: SandboxNetworkMode; cpu: string; mem: number }> = [
  { key: "minimal", name: "精简隔离容器", image: "zhuye-flow-sandbox:latest", network: "none", cpu: "1.0", mem: 512 },
  { key: "node-dev", name: "Node.js 研发环境", image: "node:22-bookworm-slim", network: "allowlist", cpu: "2.0", mem: 2048 },
  { key: "rust-dev", name: "Rust 编译环境", image: "rust:1.89-slim-bookworm", network: "allowlist", cpu: "4.0", mem: 4096 },
  { key: "python-data", name: "Python 分析环境", image: "python:3.12-slim", network: "allowlist", cpu: "2.0", mem: 2048 },
];

export function SandboxProfileModal({ projectId, profiles, onClose, onChanged }: Props) {
  const ui = useUiFeedback();
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [image, setImage] = useState("zhuye-flow-sandbox:latest");
  const [driver, setDriver] = useState("docker");
  const [networkMode, setNetworkMode] = useState<SandboxNetworkMode>("allowlist");
  const [domainsRaw, setDomainsRaw] = useState("");
  const [cpu, setCpu] = useState("2.0");
  const [memMb, setMemMb] = useState("1024");
  const [pidsLimit, setPidsLimit] = useState("256");
  const [user, setUser] = useState("1000:1000");
  const [readOnlyRootfs, setReadOnlyRootfs] = useState(false);

  async function saveProfile() {
    if (!key.trim() || !name.trim()) {
      ui.error("请填写模板 key 与名称");
      return;
    }
    const spec: SandboxSpec = {
      mode: "persistent",
      driver,
      image: image.trim() || null,
      network_mode: networkMode,
      allowed_domains: domainsRaw.split(",").map((s) => s.trim()).filter(Boolean),
      cpu_limit: cpu.trim() || null,
      memory_mb: Number.parseInt(memMb, 10) || 1024,
      pids_limit: Number.parseInt(pidsLimit, 10) || 256,
      security: {
        user: user.trim() || null,
        read_only_rootfs: readOnlyRootfs,
        cap_drop: ["ALL"],
        no_new_privileges: true,
      },
    };
    try {
      await flowExtApi.createSandboxProfile({
        project_id: projectId,
        key: key.trim(),
        name: name.trim(),
        description: description.trim(),
        spec,
      });
      ui.success("已创建沙箱环境模板");
      setKey("");
      setName("");
      setDescription("");
      onChanged();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function removeProfile(id: string) {
    try {
      await flowExtApi.deleteSandboxProfile(id);
      ui.success("已删除模板");
      onChanged();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0,0,0,0.55)",
        display: "grid",
        placeItems: "center",
        zIndex: 80,
        padding: "1rem",
      }}
    >
      <div className="zf-card" style={{ width: "min(760px, 100%)", maxHeight: "90vh", overflowY: "auto", display: "grid", gap: "0.75rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>沙箱环境模板（Profiles）管理</strong>
          <button className="zf-btn" onClick={onClose}>关闭</button>
        </div>

        <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
          <span style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>快速预设:</span>
          {PRESETS.map((p) => (
            <button
              key={p.key}
              className="zf-btn"
              style={{ padding: "0.2rem 0.5rem", fontSize: "0.73rem" }}
              onClick={() => {
                setKey(p.key);
                setName(p.name);
                setImage(p.image);
                setNetworkMode(p.network);
                setCpu(p.cpu);
                setMemMb(String(p.mem));
              }}
            >
              {p.name}
            </button>
          ))}
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" }}>
          <input className="zf-input" placeholder="key (e.g. rust-ci)" value={key} onChange={(e) => setKey(e.target.value)} />
          <input className="zf-input" placeholder="显示名称" value={name} onChange={(e) => setName(e.target.value)} />
          <input className="zf-input" placeholder="镜像名" value={image} onChange={(e) => setImage(e.target.value)} />
          <select className="zf-select" value={driver} onChange={(e) => setDriver(e.target.value)}>
            <option value="docker">docker</option>
            <option value="gvisor">gvisor (runsc / warm commit)</option>
            <option value="auto">auto</option>
            <option value="os_sandbox">os_sandbox</option>
            <option value="cow">cow</option>
          </select>
          <select className="zf-select" value={networkMode} onChange={(e) => setNetworkMode(e.target.value as SandboxNetworkMode)}>
            <option value="none">none（断网）</option>
            <option value="allowlist">allowlist（代理白名单）</option>
            <option value="bridge">bridge</option>
            <option value="host">host</option>
          </select>
          <input className="zf-input" placeholder="允许域名（逗号分隔）" value={domainsRaw} onChange={(e) => setDomainsRaw(e.target.value)} />
          <input className="zf-input" placeholder="CPU (e.g. 2.0)" value={cpu} onChange={(e) => setCpu(e.target.value)} />
          <input className="zf-input" placeholder="内存 MB" value={memMb} onChange={(e) => setMemMb(e.target.value)} />
          <input className="zf-input" placeholder="PIDs 上限" value={pidsLimit} onChange={(e) => setPidsLimit(e.target.value)} />
          <input className="zf-input" placeholder="非 root 用户 (1000:1000)" value={user} onChange={(e) => setUser(e.target.value)} />
        </div>
        <label style={{ display: "flex", gap: 6, alignItems: "center", fontSize: "0.8rem" }}>
          <input type="checkbox" checked={readOnlyRootfs} onChange={(e) => setReadOnlyRootfs(e.target.checked)} />
          启用只读根文件系统 (read_only_rootfs)
        </label>
        <input className="zf-input" placeholder="模板描述（可选）" value={description} onChange={(e) => setDescription(e.target.value)} />
        <button className="zf-btn zf-btn-primary" onClick={() => void saveProfile()}>保存环境模板</button>

        <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: "0.6rem", display: "grid", gap: "0.45rem" }}>
          <strong style={{ fontSize: "0.84rem" }}>现有模板（{profiles.length}）</strong>
          {profiles.map((p) => (
            <div key={p.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "0.45rem 0.6rem", border: "1px solid var(--border-subtle)", borderRadius: 6, fontSize: "0.78rem" }}>
              <div>
                <strong>{p.name}</strong> <span className="zf-badge">{p.key}</span>{" "}
                <span style={{ color: "var(--text-muted)" }}>{p.spec_json.image ?? "-"} · {p.spec_json.network_mode ?? "none"}</span>
              </div>
              {!p.is_builtin && (
                <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }} onClick={() => void removeProfile(p.id)}>
                  删除
                </button>
              )}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
