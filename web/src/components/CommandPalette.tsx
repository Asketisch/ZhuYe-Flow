import { useEffect, useMemo, useState } from "react";
import type { RunRecord, WorkflowRecord } from "../types/flow";

export interface PaletteCommand {
  id: string;
  group: string;
  title: string;
  subtitle?: string;
  action: () => void;
}

interface Props {
  open: boolean;
  onClose: () => void;
  workflows: WorkflowRecord[];
  runs: RunRecord[];
  onNavigate: (tab: string) => void;
  onOpenRun: (runId: string) => void;
  onOpenWizard: () => void;
}

export function CommandPalette({
  open,
  onClose,
  workflows,
  runs,
  onNavigate,
  onOpenRun,
  onOpenWizard,
}: Props) {
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!open) setQuery("");
  }, [open]);

  const commands = useMemo<PaletteCommand[]>(() => {
    const navs: PaletteCommand[] = [
      { id: "nav:workbench", group: "工作区导航", title: "AI 对话工作台", subtitle: "主机器人对话与工作区协同", action: () => onNavigate("workbench") },
      { id: "nav:dashboard", group: "工作区导航", title: "统计分析与业务域报表", subtitle: "Runs/Cost 趋势与 P50/P95 交付周期", action: () => onNavigate("dashboard") },
      { id: "nav:issues", group: "工作区导航", title: "需求工作项看板", subtitle: "AI 澄清、MR 交付与一键派发", action: () => onNavigate("issues") },
      { id: "nav:approvals", group: "工作区导航", title: "待我确认审批池", subtitle: "人工关口与引导重跑", action: () => onNavigate("approvals") },
      { id: "nav:studio", group: "工作区导航", title: "流程编排画布 & TOML", subtitle: "React Flow 双向编排", action: () => onNavigate("studio") },
      { id: "nav:markets", group: "配置中心", title: "知识库 · MCP 市场 · SkillHub", subtitle: "WeKnora/Notion/MCP 一键安装", action: () => onNavigate("markets") },
      { id: "nav:ops", group: "配置中心", title: "Runners · 通知通道 · AI 定时 · RSI 进化", subtitle: "执行机节点、企微/飞书与自我进化", action: () => onNavigate("ops") },
      { id: "nav:account", group: "配置中心", title: "个人设置 · PAT 密钥 · 业务域治理", subtitle: "Git SSH/HTTP、GitHub 与入组审批", action: () => onNavigate("account") },
      { id: "wiz:quick", group: "快捷向导", title: "打开四步快速接入向导", subtitle: "快速完成项目、模型与执行器配置", action: onOpenWizard },
    ];
    const wfCmds: PaletteCommand[] = workflows.slice(0, 10).map((w) => ({
      id: `wf:${w.id}`,
      group: "工作流模板",
      title: `${w.name} (${w.key})`,
      subtitle: w.description || "跳转到流程编排工作区",
      action: () => onNavigate("studio"),
    }));
    const runCmds: PaletteCommand[] = runs.slice(0, 10).map((r) => ({
      id: `run:${r.id}`,
      group: "最近运行实例",
      title: `Run ${r.id.slice(0, 8)} · ${r.status}`,
      subtitle: r.work_branch || r.created_at,
      action: () => onOpenRun(r.id),
    }));
    return [...navs, ...wfCmds, ...runCmds];
  }, [workflows, runs, onNavigate, onOpenRun, onOpenWizard]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter(
      (c) =>
        c.title.toLowerCase().includes(q) ||
        (c.subtitle && c.subtitle.toLowerCase().includes(q)) ||
        c.group.toLowerCase().includes(q),
    );
  }, [commands, query]);

  if (!open) return null;

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0,0,0,0.62)",
        zIndex: 999,
        display: "grid",
        placeItems: "start center",
        paddingTop: "10vh",
      }}
      onClick={onClose}
    >
      <div
        className="zf-card"
        style={{ width: "min(640px, 92vw)", padding: 0, overflow: "hidden", boxShadow: "0 24px 60px rgba(0,0,0,0.45)" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ padding: "0.75rem 1rem", borderBottom: "1px solid var(--border-subtle)", display: "flex", gap: "0.5rem" }}>
          <input
            autoFocus
            className="zf-input"
            placeholder="输入页面、工作流、Run ID 或操作名称 (Esc 关闭)..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") onClose();
              if (e.key === "Enter" && filtered[0]) {
                filtered[0].action();
                onClose();
              }
            }}
          />
          <button className="zf-btn" onClick={onClose}>Esc</button>
        </div>
        <div style={{ maxHeight: 380, overflowY: "auto", padding: "0.4rem" }}>
          {filtered.map((cmd) => (
            <button
              key={cmd.id}
              onClick={() => {
                cmd.action();
                onClose();
              }}
              style={{
                width: "100%",
                textAlign: "left",
                padding: "0.55rem 0.75rem",
                background: "transparent",
                border: "none",
                borderRadius: 6,
                cursor: "pointer",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                color: "var(--text-primary)",
              }}
              onMouseEnter={(e) => (e.currentTarget.style.background = "var(--bg-subtle)")}
              onMouseLeave={(e) => (e.currentTarget.style.background = "transparent")}
            >
              <div>
                <div style={{ fontWeight: 500, fontSize: "0.9rem" }}>{cmd.title}</div>
                {cmd.subtitle && (
                  <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>{cmd.subtitle}</div>
                )}
              </div>
              <span className="zf-badge">{cmd.group}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
