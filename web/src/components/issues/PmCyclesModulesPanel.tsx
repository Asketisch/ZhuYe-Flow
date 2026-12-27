import { useCallback, useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { IssueCycleItem, IssueModuleItem } from "../../types/flowRoadmap";
import { IconPlus, IconTrash } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  projectId: string;
}

/** 轻量迭代周期（Cycles）与需求模块（Modules）管理面板。 */
export function PmCyclesModulesPanel({ projectId }: Props) {
  const ui = useUiFeedback();
  const [cycles, setCycles] = useState<IssueCycleItem[]>([]);
  const [modules, setModules] = useState<IssueModuleItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [cycleName, setCycleName] = useState("");
  const [startDate, setStartDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [endDate, setEndDate] = useState(() =>
    new Date(Date.now() + 14 * 86_400_000).toISOString().slice(0, 10),
  );
  const [moduleName, setModuleName] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    setErr(null);
    try {
      const [c, m] = await Promise.all([
        flowRoadmapApi.listCycles(projectId),
        flowRoadmapApi.listModules(projectId),
      ]);
      setCycles(c.items || []);
      setModules(m.items || []);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  async function handleAddCycle() {
    if (!cycleName.trim()) return;
    if (endDate < startDate) {
      ui.error("结束日期不能早于开始日期");
      return;
    }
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

  async function handleDeleteCycle(c: IssueCycleItem) {
    const ok = await ui.confirm({
      title: "删除迭代周期",
      message: `确定删除迭代周期「${c.name}」？（关联需求不会被删除）`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowRoadmapApi.deleteCycle(projectId, c.id);
      ui.success("已删除迭代周期");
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

  async function handleDeleteModule(m: IssueModuleItem) {
    const ok = await ui.confirm({
      title: "删除需求模块",
      message: `确定删除需求模块「${m.name}」？（关联需求不会被删除）`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowRoadmapApi.deleteModule(projectId, m.id);
      ui.success("已删除需求模块");
      await load();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.75rem" }}>
      {err && (
        <div className="zf-card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", color: "var(--status-danger)", fontSize: "0.82rem" }}>
          <span>加载失败：{err}</span>
          <button type="button" className="zf-btn" onClick={() => void load()}>重试</button>
        </div>
      )}
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.75rem" }}>
        <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>迭代周期 (Cycles)</strong>
            {loading && <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>加载中…</span>}
          </div>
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
                <div key={c.id} style={{ padding: "0.5rem 0.65rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem", gap: 8 }}>
                  <div>
                    <strong>{c.name}</strong>
                    <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                      {c.start_date} → {c.end_date}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                    <span className="zf-badge">{state}</span>
                    <span className="zf-badge">{c.issue_count} 项</span>
                    <button
                      type="button"
                      className="zf-btn zf-btn-danger"
                      style={{ padding: "0.18rem 0.38rem" }}
                      aria-label={`删除迭代 ${c.name}`}
                      onClick={() => void handleDeleteCycle(c)}
                    >
                      <IconTrash size={12} />
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>

        <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>需求模块 (Modules)</strong>
            {loading && <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>加载中…</span>}
          </div>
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
              <div key={m.id} style={{ padding: "0.5rem 0.65rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem", gap: 8 }}>
                <strong>{m.name}</strong>
                <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                  <span className="zf-badge">{m.status}</span>
                  <span className="zf-badge">{m.issue_count} 项</span>
                  <button
                    type="button"
                    className="zf-btn zf-btn-danger"
                    style={{ padding: "0.18rem 0.38rem" }}
                    aria-label={`删除模块 ${m.name}`}
                    onClick={() => void handleDeleteModule(m)}
                  >
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
