import { useEffect, useMemo, useState } from "react";
import type { Locale } from "../i18n/translations";
import type { AgentRoleRow, ApprovalRecord, RunRecord, SandboxRecord, WorkflowRecord } from "../types/flow";
import { IconSearch } from "./ui/Icons";

export interface PaletteCommand {
  id: string;
  category: "nav" | "approval" | "workflow" | "run" | "role" | "sandbox";
  group: string;
  title: string;
  subtitle?: string;
  action: () => void;
}

interface Props {
  open: boolean;
  locale: Locale;
  onClose: () => void;
  workflows: WorkflowRecord[];
  runs: RunRecord[];
  approvals?: ApprovalRecord[];
  roles?: AgentRoleRow[];
  sandboxes?: SandboxRecord[];
  onNavigate: (tab: string) => void;
  onOpenWorkflow?: (workflowId: string) => void;
  onOpenRun: (runId: string) => void;
  onOpenWizard: () => void;
}

export function CommandPalette({
  open,
  locale,
  onClose,
  workflows,
  runs,
  approvals = [],
  roles = [],
  sandboxes = [],
  onNavigate,
  onOpenWorkflow,
  onOpenRun,
  onOpenWizard,
}: Props) {
  const [query, setQuery] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [catFilter, setCatFilter] = useState<string>("all");
  const isZh = locale === "zh";

  useEffect(() => {
    if (!open) {
      setQuery("");
      setSelectedIdx(0);
      setCatFilter("all");
    }
  }, [open]);

  const commands = useMemo<PaletteCommand[]>(() => {
    const navGroup = isZh ? "工作区导航" : "Navigation";
    const cfgGroup = isZh ? "配置与治理" : "Platform";
    const navs: PaletteCommand[] = [
      { id: "nav:workbench", category: "nav", group: navGroup, title: isZh ? "AI 对话工作台" : "AI Workbench", subtitle: isZh ? "AI 助手对话、@ 引用与工作区协同" : "AI chat, @ mentions & workspace IDE", action: () => onNavigate("workbench") },
      { id: "nav:dashboard", category: "nav", group: navGroup, title: isZh ? "总览分析与报表" : "Analytics & Reports", subtitle: isZh ? "Runs/Cost 趋势与业务域 P50/P95 周期" : "Trends, cost & delivery metrics", action: () => onNavigate("dashboard") },
      { id: "nav:projects", category: "nav", group: navGroup, title: isZh ? "项目与仓库空间" : "Projects & Repositories", subtitle: isZh ? "项目列表、成员 RBAC 与 Git 仓库" : "Projects, members & Git repos", action: () => onNavigate("projects") },
      { id: "nav:issues", category: "nav", group: navGroup, title: isZh ? "需求看板" : "Issues & Kanban", subtitle: isZh ? "需求澄清、看板流转与一键派发" : "Triage, clarify, Kanban & dispatch", action: () => onNavigate("issues") },
      { id: "nav:approvals", category: "nav", group: navGroup, title: isZh ? "待我确认审批池" : "Approvals Inbox", subtitle: isZh ? "人工关口决策与引导重跑" : "Human-in-the-loop approvals", action: () => onNavigate("approvals") },
      { id: "nav:studio", category: "nav", group: navGroup, title: isZh ? "工作流编排画布" : "Workflow Studio", subtitle: isZh ? "React Flow 与 TOML 双向编排" : "Visual canvas & TOML editor", action: () => onNavigate("studio") },
      { id: "nav:runs", category: "nav", group: navGroup, title: isZh ? "运行监控面板" : "Run Inspector", subtitle: isZh ? "SSE 实时轨迹、Diff 与产物预览" : "Live events, artifacts & workspace diff", action: () => onNavigate("runs") },
      { id: "nav:sandboxes", category: "nav", group: cfgGroup, title: isZh ? "沙盒环境管理" : "Sandboxes", subtitle: isZh ? "常驻容器与临时隔离环境" : "Persistent & ephemeral environments", action: () => onNavigate("sandboxes") },
      { id: "nav:markets", category: "nav", group: cfgGroup, title: isZh ? "知识库 · MCP · SkillHub" : "Knowledge & Markets", subtitle: isZh ? "知识连接器、MCP 与技能商店" : "Connectors, MCP & skill hub", action: () => onNavigate("markets") },
      { id: "nav:ops", category: "nav", group: cfgGroup, title: isZh ? "机器 · 通知 · 定时 · 进化" : "Runners & RSI Ops", subtitle: isZh ? "执行机、通知通道、定时任务与进化" : "Runners, bots, cron & evolution", action: () => onNavigate("ops") },
      { id: "nav:admin", category: "nav", group: cfgGroup, title: isZh ? "角色 · 规则 · 凭据资产库" : "Catalog & Vault", subtitle: isZh ? "Role/Rule/Skill/MCP 与加密保险箱" : "Roles, rules, skills, MCPs & vault", action: () => onNavigate("admin") },
      { id: "nav:account", category: "nav", group: cfgGroup, title: isZh ? "个人设置 · PAT · 治理" : "Account & Governance", subtitle: isZh ? "偏好、PAT 密钥与入组审批" : "Preferences, PATs & domains", action: () => onNavigate("account") },
      { id: "wiz:quick", category: "nav", group: isZh ? "快捷向导" : "Wizard", title: isZh ? "打开四步快速接入向导" : "Open Quick Setup Wizard", subtitle: isZh ? "快速完成项目、PAT 密钥与 Runner 接入" : "Setup project, PAT & runner", action: onOpenWizard },
    ];
    const approvalCmds: PaletteCommand[] = approvals.slice(0, 12).map((a) => ({
      id: `app:${a.id}`,
      category: "approval",
      group: isZh ? "待审批" : "Approval",
      title: `#${a.node_id} · ${a.interaction_kind || "approval"}`,
      subtitle: a.prompt,
      action: () => onNavigate("approvals"),
    }));
    const wfCmds: PaletteCommand[] = workflows.slice(0, 15).map((w) => ({
      id: `wf:${w.id}`,
      category: "workflow",
      group: isZh ? "工作流" : "Workflow",
      title: `${w.name} (${w.key})`,
      subtitle: w.description || (isZh ? "在 Studio 中打开此工作流" : "Open in Workflow Studio"),
      action: () => (onOpenWorkflow ? onOpenWorkflow(w.id) : onNavigate("studio")),
    }));
    const runCmds: PaletteCommand[] = runs.slice(0, 12).map((r) => ({
      id: `run:${r.id}`,
      category: "run",
      group: "Run",
      title: `Run ${r.id.slice(0, 8)} · ${r.status}`,
      subtitle: r.work_branch || r.created_at,
      action: () => onOpenRun(r.id),
    }));
    const roleCmds: PaletteCommand[] = roles.slice(0, 10).map((r) => ({
      id: `role:${r.id}`,
      category: "role",
      group: isZh ? "角色" : "Role",
      title: `${r.name} (@${r.key})`,
      subtitle: r.description || r.default_harness || "Agent Role",
      action: () => onNavigate("admin"),
    }));
    const sbxCmds: PaletteCommand[] = sandboxes.slice(0, 8).map((s) => ({
      id: `sbx:${s.id}`,
      category: "sandbox",
      group: isZh ? "沙盒" : "Sandbox",
      title: `${s.name} · ${s.status}`,
      subtitle: `${s.driver} (${s.mode})`,
      action: () => onNavigate("sandboxes"),
    }));
    return [...approvalCmds, ...navs, ...wfCmds, ...runCmds, ...roleCmds, ...sbxCmds];
  }, [approvals, workflows, runs, roles, sandboxes, isZh, onNavigate, onOpenWorkflow, onOpenRun, onOpenWizard]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return commands.filter((c) => {
      if (catFilter !== "all" && c.category !== catFilter) return false;
      if (!q) return true;
      return (
        c.title.toLowerCase().includes(q) ||
        (c.subtitle && c.subtitle.toLowerCase().includes(q)) ||
        c.group.toLowerCase().includes(q)
      );
    });
  }, [commands, query, catFilter]);

  useEffect(() => {
    if (selectedIdx >= filtered.length) {
      setSelectedIdx(Math.max(0, filtered.length - 1));
    }
  }, [filtered.length, selectedIdx]);

  if (!open) return null;

  const filterChips: Array<[string, string]> = [
    ["all", isZh ? "全部" : "All"],
    ["approval", isZh ? "待审批" : "Approvals"],
    ["nav", isZh ? "页面" : "Pages"],
    ["workflow", isZh ? "工作流" : "Workflows"],
    ["run", "Runs"],
    ["role", isZh ? "角色" : "Roles"],
  ];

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
        style={{
          width: "min(680px, 94vw)",
          padding: 0,
          overflow: "hidden",
          boxShadow: "0 24px 60px rgba(0,0,0,0.48)",
        }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          style={{
            padding: "0.75rem 1rem",
            borderBottom: "1px solid var(--border-subtle)",
            display: "flex",
            alignItems: "center",
            gap: "0.55rem",
          }}
        >
          <IconSearch size={16} />
          <input
            autoFocus
            className="zf-input"
            placeholder={
              isZh
                ? "搜索页面、工作流、Run ID、角色或命令 (↑↓ 选择，Enter 打开，Esc 关闭)..."
                : "Search pages, workflows, runs, roles (↑↓ select, Enter open, Esc close)..."
            }
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                onClose();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setSelectedIdx((i) => Math.min(filtered.length - 1, i + 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setSelectedIdx((i) => Math.max(0, i - 1));
              } else if (e.key === "Enter" && filtered[selectedIdx]) {
                e.preventDefault();
                filtered[selectedIdx].action();
                onClose();
              }
            }}
          />
          <button className="zf-btn" onClick={onClose}>
            Esc
          </button>
        </div>

        <div
          style={{
            display: "flex",
            gap: 6,
            padding: "0.45rem 0.9rem",
            borderBottom: "1px solid var(--border-subtle)",
            background: "var(--bg-subtle)",
            flexWrap: "wrap",
          }}
        >
          {filterChips.map(([k, label]) => (
            <button
              key={k}
              className={`zf-btn ${catFilter === k ? "zf-btn-primary" : ""}`}
              style={{ padding: "0.2rem 0.55rem", fontSize: "0.75rem" }}
              onClick={() => {
                setCatFilter(k);
                setSelectedIdx(0);
              }}
            >
              {label}
            </button>
          ))}
        </div>

        <div style={{ maxHeight: 380, overflowY: "auto", padding: "0.45rem" }}>
          {filtered.length === 0 && (
            <div style={{ padding: "1.5rem", textAlign: "center", fontSize: "0.84rem", color: "var(--text-muted)" }}>
              {isZh ? "未找到匹配条目" : "No matching commands"}
            </div>
          )}
          {filtered.map((cmd, idx) => {
            const active = idx === selectedIdx;
            return (
              <button
                key={cmd.id}
                onMouseEnter={() => setSelectedIdx(idx)}
                onClick={() => {
                  cmd.action();
                  onClose();
                }}
                style={{
                  width: "100%",
                  textAlign: "left",
                  padding: "0.55rem 0.75rem",
                  background: active ? "var(--bg-subtle)" : "transparent",
                  border: active ? "1px solid var(--border-strong)" : "1px solid transparent",
                  borderRadius: 6,
                  cursor: "pointer",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 10,
                  color: "var(--text-primary)",
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <div style={{ fontWeight: 500, fontSize: "0.88rem" }}>{cmd.title}</div>
                  {cmd.subtitle && (
                    <div
                      style={{
                        fontSize: "0.75rem",
                        color: "var(--text-muted)",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                    >
                      {cmd.subtitle}
                    </div>
                  )}
                </div>
                <span className="zf-badge">{cmd.group}</span>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
