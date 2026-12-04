import { useState } from "react";
import { flowApi } from "../api/client";
import type { I18nDict } from "../i18n/translations";
import type { ApprovalRecord, ProjectRecord, RunRecord, WorkflowRecord } from "../types/flow";

interface Props {
  dict: I18nDict;
  projects: ProjectRecord[];
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  runs: RunRecord[];
  approvals: ApprovalRecord[];
  onOpenRun: (runId: string) => void;
  onOpenApprovals: () => void;
  onRefresh: () => void;
}

export function DashboardPage({
  dict,
  activeProjectId,
  workflows,
  runs,
  approvals,
  onOpenRun,
  onOpenApprovals,
  onRefresh,
}: Props) {
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function handleCreateProject() {
    if (!slug.trim() || !name.trim()) return;
    setMsg(null);
    try {
      await flowApi.createProject(slug.trim(), name.trim());
      setSlug("");
      setName("");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleCloneBlueprint(wfId: string) {
    if (!activeProjectId) {
      setMsg("请先选择或创建一个项目空间");
      return;
    }
    try {
      await flowApi.cloneWorkflow(wfId, activeProjectId, true);
      setMsg("已基于该通用 SOP 蓝图派生到当前项目！");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  const blueprints = workflows.filter((w) => w.is_blueprint);

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fit, minmax(210px, 1fr))",
          gap: "0.85rem",
        }}
      >
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>{dict.navApprovals}</div>
          <div style={{ fontSize: "1.8rem", fontWeight: 700, color: "var(--accent-amber)", margin: "0.25rem 0" }}>
            {approvals.length}
          </div>
          <button className="zf-btn" onClick={onOpenApprovals}>
            处理待我确认
          </button>
        </div>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>活跃工作流 / SOP</div>
          <div style={{ fontSize: "1.8rem", fontWeight: 700, margin: "0.25rem 0" }}>
            {workflows.length}
          </div>
          <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>
            含 {blueprints.length} 套通用蓝图
          </div>
        </div>
        <div className="zf-card">
          <div style={{ color: "var(--text-muted)", fontSize: "0.8rem" }}>近期 Run 总数</div>
          <div style={{ fontSize: "1.8rem", fontWeight: 700, margin: "0.25rem 0" }}>
            {runs.length}
          </div>
          <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>
            运行中 {runs.filter((r) => r.status === "running").length}
          </div>
        </div>
      </div>

      <section className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
        <strong>{dict.createProject}</strong>
        <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
          <input
            className="zf-input"
            style={{ maxWidth: 180 }}
            placeholder="项目标识 slug (如 demo)"
            value={slug}
            onChange={(e) => setSlug(e.target.value)}
          />
          <input
            className="zf-input"
            style={{ maxWidth: 260 }}
            placeholder="项目展示名称"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <button className="zf-btn zf-btn-primary" onClick={handleCreateProject}>
            {dict.createProject}
          </button>
        </div>
        {msg && <div style={{ fontSize: "0.84rem", color: "var(--accent-amber)" }}>{msg}</div>}
      </section>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
        <section className="zf-card">
          <h3 style={{ marginTop: 0 }}>通用 SOP 蓝图库</h3>
          <div style={{ display: "grid", gap: "0.6rem" }}>
            {blueprints.length === 0 && (
              <div style={{ color: "var(--text-muted)", fontSize: "0.86rem" }}>
                暂无内置蓝图，可运行 `zhuye-flow seed-blueprints` 导入。
              </div>
            )}
            {blueprints.map((bp) => (
              <div
                key={bp.id}
                style={{
                  padding: "0.65rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: "0.5rem",
                }}
              >
                <div>
                  <div style={{ fontWeight: 600 }}>{bp.name}</div>
                  <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
                    {bp.key} · {bp.resolved_ir?.nodes?.length ?? 0} 节点
                  </div>
                </div>
                <button className="zf-btn" onClick={() => handleCloneBlueprint(bp.id)}>
                  派生到项目
                </button>
              </div>
            ))}
          </div>
        </section>

        <section className="zf-card">
          <h3 style={{ marginTop: 0 }}>最近执行</h3>
          <div style={{ display: "grid", gap: "0.6rem" }}>
            {runs.slice(0, 8).map((r) => (
              <div
                key={r.id}
                onClick={() => onOpenRun(r.id)}
                style={{
                  padding: "0.65rem",
                  borderRadius: "var(--radius-md)",
                  border: "1px solid var(--border-subtle)",
                  cursor: "pointer",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                }}
              >
                <div>
                  <div style={{ fontWeight: 600 }}>
                    {r.workflow_snapshot?.workflow?.name || r.id.slice(0, 8)}
                  </div>
                  <div style={{ fontSize: "0.76rem", color: "var(--text-muted)" }}>
                    #{r.id.slice(0, 8)} · tokens {(r.usage_totals?.input_tokens ?? 0) + (r.usage_totals?.output_tokens ?? 0)}
                  </div>
                </div>
                <span className="zf-badge">{r.status}</span>
              </div>
            ))}
          </div>
        </section>
      </div>
    </div>
  );
}
