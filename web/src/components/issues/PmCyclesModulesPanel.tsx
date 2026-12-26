import { useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { IssueCycleItem, IssueModuleItem } from "../../types/flowRoadmap";
import { IconPlus } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  projectId: string;
}

/** 轻量迭代周期（Cycles）与需求模块（Modules）管理面板。 */
export function PmCyclesModulesPanel({ projectId }: Props) {
  const ui = useUiFeedback();
  const [cycles, setCycles] = useState<IssueCycleItem[]>([]);
  const [modules, setModules] = useState<IssueModuleItem[]>([]);
  const [cycleName, setCycleName] = useState("");
  const [startDate, setStartDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [endDate, setEndDate] = useState(() =>
    new Date(Date.now() + 14 * 86_400_000).toISOString().slice(0, 10),
  );
  const [moduleName, setModuleName] = useState("");

  async function load() {
    const [c, m] = await Promise.all([
      flowRoadmapApi.listCycles(projectId).catch(() => ({ items: [] })),
      flowRoadmapApi.listModules(projectId).catch(() => ({ items: [] })),
    ]);
    setCycles(c.items || []);
    setModules(m.items || []);
  }

  useEffect(() => {
    void load();
  }, [projectId]);

  async function handleAddCycle() {
    if (!cycleName.trim()) return;
    try {
      await flowRoadmapApi.createCycle(projectId, {
        name: cycleName.trim(),
        start_date: startDate,
        end_date: endDate,
      });
      setCycleName("");
      ui.success("已创建迭代周期");
      await load();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleAddModule() {
    if (!moduleName.trim()) return;
    try {
      await flowRoadmapApi.createModule(projectId, {
        name: moduleName.trim(),
        status: "planned",
      });
      setModuleName("");
      ui.success("已创建需求模块");
      await load();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.75rem" }}>
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
        <strong>迭代周期 (Cycles)</strong>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          <input className="zf-input" style={{ flex: "1 1 120px" }} placeholder="迭代名称" value={cycleName} onChange={(e) => setCycleName(e.target.value)} />
          <input className="zf-input" style={{ width: 132 }} type="date" value={startDate} onChange={(e) => setStartDate(e.target.value)} />
          <input className="zf-input" style={{ width: 132 }} type="date" value={endDate} onChange={(e) => setEndDate(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={() => void handleAddCycle()}>
            <IconPlus size={12} /> 新建
          </button>
        </div>
        {cycles.length === 0 ? (
          <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>暂无迭代周期。</div>
        ) : (
          cycles.map((c) => {
            const today = new Date().toISOString().slice(0, 10);
            const state = today < c.start_date ? "unstarted" : today > c.end_date ? "done" : "started";
            return (
              <div key={c.id} style={{ padding: "0.5rem 0.65rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem" }}>
                <div>
                  <strong>{c.name}</strong>
                  <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                    {c.start_date} → {c.end_date}
                  </div>
                </div>
                <div style={{ display: "flex", gap: 4 }}>
                  <span className="zf-badge">{state}</span>
                  <span className="zf-badge">{c.issue_count} 项</span>
                </div>
              </div>
            );
          })
        )}
      </div>

      <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
        <strong>需求模块 (Modules)</strong>
        <div style={{ display: "flex", gap: 6 }}>
          <input className="zf-input" placeholder="模块名称" value={moduleName} onChange={(e) => setModuleName(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={() => void handleAddModule()}>
            <IconPlus size={12} /> 新建
          </button>
        </div>
        {modules.length === 0 ? (
          <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>暂无需求模块。</div>
        ) : (
          modules.map((m) => (
            <div key={m.id} style={{ padding: "0.5rem 0.65rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem" }}>
              <strong>{m.name}</strong>
              <div style={{ display: "flex", gap: 4 }}>
                <span className="zf-badge">{m.status}</span>
                <span className="zf-badge">{m.issue_count} 项</span>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
