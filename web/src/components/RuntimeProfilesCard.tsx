import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import { IconTrash } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";
import type { AgentRuntimeProfileRow, AgentRuntimeProfileSpec, AssetMergeMode } from "../types/flow";

interface Props {
  activeProjectId: string | null;
}

const csvToList = (raw: string) =>
  raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);

export function RuntimeProfilesCard({ activeProjectId }: Props) {
  const ui = useUiFeedback();
  const [profiles, setProfiles] = useState<AgentRuntimeProfileRow[]>([]);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [desc, setDesc] = useState("");
  const [harness, setHarness] = useState("");
  const [model, setModel] = useState("");
  const [skillsRaw, setSkillsRaw] = useState("");
  const [skillsMode, setSkillsMode] = useState<AssetMergeMode>("inherit");
  const [mcpsRaw, setMcpsRaw] = useState("");
  const [mcpMode, setMcpMode] = useState<AssetMergeMode>("inherit");
  const [rulesRaw, setRulesRaw] = useState("");
  const [allowedRaw, setAllowedRaw] = useState("");
  const [deniedRaw, setDeniedRaw] = useState("");
  const [enabledPluginsRaw, setEnabledPluginsRaw] = useState("");
  const [disabledPluginsRaw, setDisabledPluginsRaw] = useState("");
  const [sandboxJson, setSandboxJson] = useState("");

  async function load() {
    try {
      const res = await flowExtApi.listRuntimeProfiles(activeProjectId || undefined);
      setProfiles(res.items || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void load();
  }, [activeProjectId]);

  function resetForm() {
    setEditingId(null);
    setKey("");
    setName("");
    setDesc("");
    setHarness("");
    setModel("");
    setSkillsRaw("");
    setSkillsMode("inherit");
    setMcpsRaw("");
    setMcpMode("inherit");
    setRulesRaw("");
    setAllowedRaw("");
    setDeniedRaw("");
    setEnabledPluginsRaw("");
    setDisabledPluginsRaw("");
    setSandboxJson("");
  }

  function populate(row: AgentRuntimeProfileRow) {
    const s = row.spec_json;
    setEditingId(row.id);
    setKey(s.key || row.key);
    setName(s.name || row.name);
    setDesc(s.description || row.description || "");
    setHarness(s.harness || "");
    setModel(s.model || "");
    setSkillsRaw((s.skills || []).join(", "));
    setSkillsMode(s.skills_mode || "inherit");
    setMcpsRaw((s.mcp_servers || []).join(", "));
    setMcpMode(s.mcp_mode || "inherit");
    setRulesRaw((s.rules || []).join(", "));
    setAllowedRaw((s.allowed_tools || []).join(", "));
    setDeniedRaw((s.denied_tools || []).join(", "));
    setEnabledPluginsRaw((s.enabled_plugins || []).join(", "));
    setDisabledPluginsRaw((s.disabled_plugins || []).join(", "));
    setSandboxJson(s.sandbox ? JSON.stringify(s.sandbox, null, 2) : "");
  }

  async function save() {
    if (!key.trim()) {
      ui.error("请填写运行时配置 key");
      return;
    }
    let sandboxPatch: AgentRuntimeProfileSpec["sandbox"] = null;
    if (sandboxJson.trim()) {
      try {
        sandboxPatch = JSON.parse(sandboxJson);
      } catch (e) {
        ui.error(`沙箱覆写 JSON 解析失败: ${e instanceof Error ? e.message : String(e)}`);
        return;
      }
    }
    const spec: AgentRuntimeProfileSpec = {
      key: key.trim(),
      name: name.trim() || key.trim(),
      description: desc.trim(),
      harness: harness.trim() || null,
      model: model.trim() || null,
      skills: csvToList(skillsRaw),
      skills_mode: skillsMode,
      mcp_servers: csvToList(mcpsRaw),
      mcp_mode: mcpMode,
      rules: csvToList(rulesRaw),
      allowed_tools: csvToList(allowedRaw),
      denied_tools: csvToList(deniedRaw),
      enabled_plugins: csvToList(enabledPluginsRaw),
      disabled_plugins: csvToList(disabledPluginsRaw),
      sandbox: sandboxPatch,
    };
    try {
      if (editingId) {
        await flowExtApi.updateRuntimeProfile(editingId, spec);
        ui.success("运行时配置已更新");
      } else {
        await flowExtApi.saveRuntimeProfile(activeProjectId, spec);
        ui.success("运行时配置已创建");
      }
      resetForm();
      await load();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function remove(id: string) {
    try {
      await flowExtApi.deleteRuntimeProfile(id);
      ui.success("运行时配置已删除");
      if (editingId === id) resetForm();
      await load();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <section className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <h3 style={{ margin: 0 }}>节点运行时配置 RuntimeProfile ({profiles.length})</h3>
        {editingId && (
          <button className="zf-btn" style={{ fontSize: "0.74rem", padding: "0.18rem 0.45rem" }} onClick={resetForm}>
            取消编辑
          </button>
        )}
      </div>
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
        <input className="zf-input" placeholder="key (如 rust-isolated)" value={key} onChange={(e) => setKey(e.target.value)} />
        <input className="zf-input" placeholder="名称" value={name} onChange={(e) => setName(e.target.value)} />
        <input className="zf-input" placeholder="默认 Harness (可选)" value={harness} onChange={(e) => setHarness(e.target.value)} />
        <input className="zf-input" placeholder="默认 Model (可选)" value={model} onChange={(e) => setModel(e.target.value)} />
      </div>
      <input className="zf-input" placeholder="描述说明" value={desc} onChange={(e) => setDesc(e.target.value)} />
      <div style={{ display: "grid", gridTemplateColumns: "1fr 110px", gap: 6 }}>
        <input className="zf-input" placeholder="Skills keys (逗号分隔)" value={skillsRaw} onChange={(e) => setSkillsRaw(e.target.value)} />
        <select className="zf-select" value={skillsMode} onChange={(e) => setSkillsMode(e.target.value as AssetMergeMode)}>
          <option value="inherit">inherit</option>
          <option value="extend">extend</option>
          <option value="replace">replace</option>
        </select>
      </div>
      <div style={{ display: "grid", gridTemplateColumns: "1fr 110px", gap: 6 }}>
        <input className="zf-input" placeholder="MCP keys (逗号分隔)" value={mcpsRaw} onChange={(e) => setMcpsRaw(e.target.value)} />
        <select className="zf-select" value={mcpMode} onChange={(e) => setMcpMode(e.target.value as AssetMergeMode)}>
          <option value="inherit">inherit</option>
          <option value="extend">extend</option>
          <option value="replace">replace</option>
        </select>
      </div>
      <input className="zf-input" placeholder="Rules keys (逗号分隔)" value={rulesRaw} onChange={(e) => setRulesRaw(e.target.value)} />
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
        <input className="zf-input" placeholder="allowed_tools (逗号分隔)" value={allowedRaw} onChange={(e) => setAllowedRaw(e.target.value)} />
        <input className="zf-input" placeholder="denied_tools (逗号分隔)" value={deniedRaw} onChange={(e) => setDeniedRaw(e.target.value)} />
        <input className="zf-input" placeholder="enabled_plugins (逗号分隔)" value={enabledPluginsRaw} onChange={(e) => setEnabledPluginsRaw(e.target.value)} />
        <input className="zf-input" placeholder="disabled_plugins (逗号分隔)" value={disabledPluginsRaw} onChange={(e) => setDisabledPluginsRaw(e.target.value)} />
      </div>
      <textarea
        className="zf-textarea"
        rows={2}
        style={{ fontFamily: "var(--font-mono)", fontSize: "0.74rem" }}
        placeholder='可选沙箱覆写 JSON，如 {"image":"python:3.12-slim","network_mode":"none"}'
        value={sandboxJson}
        onChange={(e) => setSandboxJson(e.target.value)}
      />
      <button className="zf-btn zf-btn-primary" onClick={() => void save()}>
        {editingId ? "更新运行时配置" : "保存运行时配置"}
      </button>
      {profiles.map((p) => (
        <div
          key={p.id}
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            fontSize: "0.82rem",
            borderBottom: "1px solid var(--border-subtle)",
            padding: "0.3rem 0",
          }}
        >
          <span style={{ cursor: "pointer" }} onClick={() => populate(p)}>
            <strong>{p.name}</strong> ({p.key})
            {p.spec_json.sandbox?.image && (
              <span className="zf-badge" style={{ marginLeft: 6, fontSize: "0.68rem" }}>
                {p.spec_json.sandbox.image}
              </span>
            )}
          </span>
          <div style={{ display: "flex", gap: 4 }}>
            <button
              className="zf-btn"
              style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }}
              onClick={() => populate(p)}
            >
              编辑
            </button>
            {!p.is_builtin && (
              <button
                className="zf-btn zf-btn-danger"
                style={{ padding: "0.18rem 0.45rem" }}
                onClick={() => void remove(p.id)}
              >
                <IconTrash size={12} />
              </button>
            )}
          </div>
        </div>
      ))}
    </section>
  );
}
