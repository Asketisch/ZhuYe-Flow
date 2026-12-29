import { useCallback, useEffect, useRef, useState } from "react";
import type { Connection, Node } from "@xyflow/react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { FlowCanvas } from "../components/FlowCanvas";
import { ManagerSpecEditor } from "../components/ManagerSpecEditor";
import { StudioPinDebugPanel } from "../components/studio/StudioPinDebugPanel";
import { WorkflowPackageModal } from "../components/studio/WorkflowPackageModal";
import { buildSimpleLineDiff, DiffViewer } from "../components/ui/DiffViewer";
import {
  IconCheck,
  IconPlay,
  IconPlus,
  IconRedo,
  IconSparkles,
  IconTrash,
  IconUndo,
  IconX,
} from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import { WorkflowInspectorDrawer } from "../components/WorkflowInspectorDrawer";
import type { I18nDict } from "../i18n/translations";
import { autoLayoutWorkflowIr, syncPositionsToIr, type FlowNodeData } from "../studio/graphCodec";
import { renameNodeIdAtomically } from "../studio/variableRefs";
import type {
  AgentRoleRow,
  EdgeCondition,
  HarnessDescriptor,
  NodeSpec,
  PreflightReport,
  RepositoryRecord,
  SandboxRecord,
  SandboxSpec,
  WorkflowIr,
  WorkflowRecord,
  WorkflowRevisionRecord,
} from "../types/flow";

const STARTER_PRESETS: Array<{ id: string; title: string; desc: string; ir: WorkflowIr }> = [
  {
    id: "blank",
    title: "基础两步骨架 (Agent + Shell Gate)",
    desc: "适合快速验证的轻量规划与命令行校验流水线",
    ir: {
      schema_version: "v1",
      key: "custom-sop",
      name: "自定义 Task × Agent 工作流",
      description: "支持可视化画布与 TOML 双向同步",
      metadata: { metric_category: "feature", sop_lane: "fullstack" },
      defaults: { branch: "main" },
      sandbox: { mode: "ephemeral", driver: "auto" },
      nodes: [
        {
          id: "plan",
          title: "需求分析 (Agent)",
          kind: "agent",
          harness: "zhuye",
          model: "mock",
          node_prompt: "分析目标并输出方案",
          enabled: true,
          config: {},
          inject_variables: {},
          artifact_outputs: [],
          join_rule: "all_success",
          policy: { max_reworks: 2 },
        },
        {
          id: "verify",
          title: "执行校验 (Shell)",
          kind: "task",
          executor: "shell",
          enabled: true,
          config: { command: "echo ok" },
          inject_variables: {},
          artifact_outputs: [],
          join_rule: "all_success",
          policy: {},
        },
      ],
      edges: [{ id: "e_plan_verify", source: "plan", target: "verify", condition: { type: "on_success" } }],
      finally_nodes: [],
    },
  },
  {
    id: "delivery",
    title: "标准研发交付 SOP (规划 → 编码自检 → 人工验收)",
    desc: "含 Agent 自纠错循环、确定性测试门禁与打回返工路由",
    ir: {
      schema_version: "v1",
      key: "feature-delivery-sop",
      name: "全自动需求交付流水线",
      description: "方案设计 -> 代码实现与自动化门禁 -> 人工审批放行",
      metadata: { metric_category: "feature", sop_lane: "fullstack" },
      defaults: {},
      sandbox: { mode: "ephemeral", driver: "auto", isolated_workspace: true },
      nodes: [
        {
          id: "architect",
          title: "架构设计与任务拆解",
          kind: "agent",
          harness: "zhuye",
          effort: "medium",
          node_prompt: "分析需求并输出实现清单。",
          enabled: true,
          config: {},
          inject_variables: {},
          artifact_outputs: [{ name: "design_doc", path: "design.md", required: false }],
          join_rule: "all_success",
          policy: {},
          ui: { x: 60, y: 120 },
        },
        {
          id: "implement",
          title: "实现与门禁自纠错",
          kind: "agent",
          harness: "zhuye",
          effort: "high",
          node_prompt: "实现代码并通过单元测试门禁。",
          verification: [{ name: "unit_gate", commands: ["echo test-ok"], required: true }],
          self_loop: { enabled: true, max_iterations: 2, on_exhausted: "human" },
          enabled: true,
          config: {},
          inject_variables: {},
          artifact_outputs: [],
          join_rule: "all_success",
          policy: { max_reworks: 2, reject_to: "architect" },
          ui: { x: 350, y: 120 },
        },
        {
          id: "approve",
          title: "Maintainer 验收审批",
          kind: "approval",
          prompt: "请审核代码 Diff 与自动化门禁报告。",
          assignee_roles: ["maintainer"],
          reject_to: "implement",
          enabled: true,
          config: {},
          inject_variables: {},
          artifact_outputs: [],
          join_rule: "all_success",
          policy: { reject_to: "implement" },
          ui: { x: 640, y: 120 },
        },
      ],
      edges: [
        { id: "e1", source: "architect", target: "implement", condition: { type: "on_success" } },
        { id: "e2", source: "implement", target: "approve", condition: { type: "on_success" } },
      ],
      finally_nodes: [
        {
          id: "cleanup",
          title: "收尾清理与摘要归档",
          kind: "task",
          executor: "shell",
          enabled: true,
          config: { command: "echo cleanup done" },
          inject_variables: {},
          artifact_outputs: [],
          join_rule: "all_success",
          policy: {},
        },
      ],
    },
  },
];

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  roles: AgentRoleRow[];
  harnesses: HarnessDescriptor[];
  sandboxes: SandboxRecord[];
  repositories: RepositoryRecord[];
  initialWorkflowId?: string | null;
  importedToml?: { nonce: number; toml: string } | null;
  onRefresh: () => void;
  onRunStarted: (runId: string) => void;
  onOpenModelSettings?: (executorId: string) => void;
}

export function StudioPage({
  dict,
  activeProjectId,
  workflows,
  roles,
  harnesses,
  sandboxes,
  repositories,
  initialWorkflowId,
  importedToml,
  onRefresh,
  onRunStarted,
  onOpenModelSettings,
}: Props) {
  const ui = useUiFeedback();
  const [viewMode, setViewMode] = useState<"split" | "canvas" | "toml" | "preflight">("split");
  const [selectedWfId, setSelectedWfId] = useState<string>("");
  const [history, setHistory] = useState<{
    present: WorkflowIr;
    past: WorkflowIr[];
    future: WorkflowIr[];
  }>({ present: STARTER_PRESETS[0].ir, past: [], future: [] });
  const ir = history.present;
  const past = history.past;
  const future = history.future;
  const setIrDirect = useCallback((next: WorkflowIr, resetHistory = false) => {
    setHistory((h) => (resetHistory ? { present: next, past: [], future: [] } : { ...h, present: next }));
  }, []);
  const [tomlSrc, setTomlSrc] = useState<string>("");
  const [lastEditSource, setLastEditSource] = useState<"canvas" | "toml">("canvas");
  const [dirty, setDirty] = useState(false);

  const [revisions, setRevisions] = useState<WorkflowRevisionRecord[]>([]);
  const [compareRev, setCompareRev] = useState<WorkflowRevisionRecord | null>(null);
  const [showRevisions, setShowRevisions] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showStarterModal, setShowStarterModal] = useState(false);
  const [showPackageModal, setShowPackageModal] = useState(false);

  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);
  const [preflight, setPreflight] = useState<PreflightReport | null>(null);

  const [runRepoId, setRunRepoId] = useState<string>("");
  const [runBaseBranch, setRunBaseBranch] = useState<string>("");
  const [runWorkBranch, setRunWorkBranch] = useState<string>("");
  const [inputsJson, setInputsJson] = useState<string>("{}");
  const [busy, setBusy] = useState(false);

  const selectedWfRecord = workflows.find((w) => w.id === selectedWfId) ?? null;

  const commitIr = useCallback((updater: WorkflowIr | ((prev: WorkflowIr) => WorkflowIr)) => {
    setHistory((h) => {
      const next = typeof updater === "function" ? updater(h.present) : updater;
      return {
        present: next,
        past: [...h.past.slice(-24), h.present],
        future: [],
      };
    });
    setLastEditSource("canvas");
    setDirty(true);
  }, []);

  const handleUndo = useCallback(() => {
    setHistory((h) => {
      if (h.past.length === 0) return h;
      const previous = h.past[h.past.length - 1];
      return {
        present: previous,
        past: h.past.slice(0, -1),
        future: [h.present, ...h.future.slice(0, 24)],
      };
    });
    setDirty(true);
  }, []);

  const handleRedo = useCallback(() => {
    setHistory((h) => {
      if (h.future.length === 0) return h;
      const next = h.future[0];
      return {
        present: next,
        past: [...h.past.slice(-24), h.present],
        future: h.future.slice(1),
      };
    });
    setDirty(true);
  }, []);

  function selectWorkflow(wf: WorkflowRecord) {
    setSelectedWfId(wf.id);
    setIrDirect(wf.resolved_ir, true);
    setTomlSrc(wf.source_toml);
    setLastEditSource(wf.extends_ref ? "toml" : "canvas");
    setDirty(false);
    setSelectedNodeId(null);
    setSelectedEdgeId(null);
    setPreflight(null);
    void flowApi.getWorkflowDetail(wf.id).then((d) => setRevisions(d.revisions)).catch(() => setRevisions([]));
  }

  useEffect(() => {
    if (initialWorkflowId) {
      const target = workflows.find((w) => w.id === initialWorkflowId);
      if (target && target.id !== selectedWfId) {
        selectWorkflow(target);
      }
    } else if (!selectedWfId && workflows.length > 0) {
      selectWorkflow(workflows[0]);
    }
  }, [workflows, initialWorkflowId]);

  useEffect(() => {
    if (!importedToml?.toml) return;
    setSelectedWfId("");
    setTomlSrc(importedToml.toml);
    setLastEditSource("toml");
    setViewMode("split");
    setDirty(true);
    void flowApi
      .validateWorkflow({ project_id: activeProjectId, source_toml: importedToml.toml })
      .then((res) => {
        setIrDirect(res.resolved_ir, true);
        setPreflight(res.preflight);
        ui.success("已从对话工作台导入 TOML 草案到 Studio 画布");
      })
      .catch((e) => ui.error(e instanceof Error ? e.message : String(e)));
  }, [importedToml?.nonce]);

  const syncFromCanvas = useCallback(async (targetIr: WorkflowIr) => {
    // 保护 extends 增量 TOML 源码：若当前未从画布修改，切换视图时不要用展开后的规范 TOML 覆写源码。
    if (lastEditSource === "toml" && tomlSrc.trim()) {
      return;
    }
    if (!dirty && tomlSrc.trim() && /^\s*extends\s*=/m.test(tomlSrc)) {
      return;
    }
    try {
      const res = await flowApi.validateWorkflow({ project_id: activeProjectId, ir: targetIr });
      setTomlSrc(res.canonical_toml);
      setPreflight(res.preflight);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }, [activeProjectId, dirty, lastEditSource, tomlSrc, ui]);

  async function validateCurrent() {
    try {
      const useToml = (lastEditSource === "toml" || viewMode === "toml") && tomlSrc.trim();
      const res = await flowApi.validateWorkflow(
        useToml
          ? { project_id: activeProjectId, source_toml: tomlSrc }
          : { project_id: activeProjectId, ir },
      );
      setIrDirect(res.resolved_ir);
      if (!useToml || !/^\s*extends\s*=/m.test(tomlSrc)) {
        setTomlSrc(res.canonical_toml);
      }
      const extPref = await flowApi
        .preflightInline({ project_id: activeProjectId, source_toml: res.canonical_toml })
        .catch(() => res.preflight);
      setPreflight(extPref);
      if (extPref.ready) {
        ui.success("TOML 解析、拓扑校验与预检全部就绪");
      } else {
        ui.info(`校验通过，预检发现 ${extPref.issues.length} 项注意事项`);
        setViewMode("preflight");
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function saveWorkflow(publish: boolean) {
    if (!activeProjectId) {
      ui.error("请先在顶部选择一个项目空间后再保存");
      return;
    }
    setBusy(true);
    try {
      const useToml = (lastEditSource === "toml" || viewMode === "toml") && tomlSrc.trim();
      const expected_updated_at = selectedWfRecord?.updated_at;
      const payload = useToml
        ? { project_id: activeProjectId, source_toml: tomlSrc, publish, expected_updated_at }
        : { project_id: activeProjectId, ir, publish, expected_updated_at };
      const saved = await flowApi.saveWorkflow(payload);
      setSelectedWfId(saved.id);
      setIrDirect(saved.resolved_ir, true);
      setTomlSrc(saved.source_toml);
      setDirty(false);
      setLastEditSource(saved.extends_ref ? "toml" : "canvas");
      ui.success(publish ? `已发布修订 v${saved.current_revision}` : `已保存草稿 v${saved.current_revision}`);
      onRefresh();
      void flowApi.getWorkflowDetail(saved.id).then((d) => setRevisions(d.revisions)).catch(() => {});
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleCloneToProject() {
    if (!selectedWfId || !activeProjectId) {
      ui.error("请先选择目标项目空间");
      return;
    }
    try {
      const cloned = await flowApi.cloneWorkflow(selectedWfId, activeProjectId, true);
      selectWorkflow(cloned);
      onRefresh();
      ui.success(`已派生工作流「${cloned.name}」到当前项目`);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleExportPackage() {
    if (!selectedWfId) {
      ui.error(dict.pkgExportNeedSaved);
      return;
    }
    try {
      const pkg = await flowExtApi.exportWorkflowPackage(selectedWfId);
      const blob = new Blob([JSON.stringify(pkg, null, 2)], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${pkg.manifest.workflow_key || "workflow"}.ifpkg.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      URL.revokeObjectURL(url);
      ui.success(dict.pkgExportSuccess);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleRestoreRevision(rev: number) {
    if (!selectedWfId) return;
    try {
      const restored = await flowApi.restoreWorkflowRevision(selectedWfId, rev);
      selectWorkflow(restored);
      setCompareRev(null);
      onRefresh();
      ui.success(`已恢复历史修订 v${rev}`);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteWorkflow() {
    if (!selectedWfId) return;
    const ok = await ui.confirm({
      title: "删除工作流",
      message: `确定永久删除工作流「${selectedWfRecord?.name || ir.name}」？`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowApi.deleteWorkflow(selectedWfId);
      setSelectedWfId("");
      setIrDirect(STARTER_PRESETS[0].ir, true);
      setTomlSrc("");
      setDirty(false);
      ui.success("工作流已删除");
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function triggerRun() {
    if (!selectedWfId) {
      ui.error("请先保存工作流后再触发运行");
      return;
    }
    setBusy(true);
    try {
      const parsedInputs = JSON.parse(inputsJson || "{}") as Record<string, unknown>;
      const run = await flowApi.triggerRun(selectedWfId, {
        inputs: parsedInputs,
        repository_id: runRepoId || null,
        base_branch: runBaseBranch.trim() || null,
        work_branch: runWorkBranch.trim() || null,
      });
      ui.success(`已触发工作流 Run ${run.id.slice(0, 8)}`);
      onRunStarted(run.id);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const rawSelectedNodeId = selectedNodeId?.replace(/^finally::/, "") ?? null;
  const isFinallySelected = selectedNodeId?.startsWith("finally::") ?? false;
  const selectedNode =
    (rawSelectedNodeId
      ? (isFinallySelected
          ? ir.finally_nodes.find((n) => n.id === rawSelectedNodeId)
          : ir.nodes.find((n) => n.id === rawSelectedNodeId))
      : null) ?? null;
  const selectedEdge =
    selectedEdgeId ? ir.edges.find((e, idx) => (e.id || `edge_${idx}`) === selectedEdgeId) ?? null : null;

  function patchSelectedNode(patch: Partial<NodeSpec>) {
    if (!rawSelectedNodeId) return;
    commitIr((prev) => {
      const key = isFinallySelected ? "finally_nodes" : "nodes";
      return {
        ...prev,
        [key]: prev[key].map((n) => (n.id === rawSelectedNodeId ? { ...n, ...patch } : n)),
      };
    });
  }

  function renameSelectedNodeId(newId: string) {
    if (!rawSelectedNodeId || !newId || newId === rawSelectedNodeId) return;
    const trimmed = newId.trim();
    if (!/^[a-zA-Z0-9_-]+$/.test(trimmed)) {
      ui.error("节点 ID 仅支持字母、数字、下划线和连字符");
      return;
    }
    const allIds = [...ir.nodes, ...ir.finally_nodes].map((n) => n.id);
    if (allIds.includes(trimmed)) {
      ui.error(`节点 ID "${trimmed}" 已存在`);
      return;
    }
    let rewriteCount = 0;
    commitIr((prev) => {
      const result = renameNodeIdAtomically(prev, rawSelectedNodeId, trimmed);
      rewriteCount = result.refRewriteCount;
      return result.ir;
    });
    setSelectedNodeId(isFinallySelected ? `finally::${trimmed}` : trimmed);
    ui.success(
      rewriteCount > 0
        ? `节点已重命名为 #${trimmed}，同步改写 ${rewriteCount} 处模板引用`
        : `节点已重命名为 #${trimmed}`,
    );
  }

  function deleteSelectedNode() {
    if (!rawSelectedNodeId) return;
    commitIr((prev) => ({
      ...prev,
      nodes: isFinallySelected ? prev.nodes : prev.nodes.filter((n) => n.id !== rawSelectedNodeId),
      finally_nodes: isFinallySelected ? prev.finally_nodes.filter((n) => n.id !== rawSelectedNodeId) : prev.finally_nodes,
      edges: prev.edges.filter((e) => e.source !== rawSelectedNodeId && e.target !== rawSelectedNodeId),
    }));
    setSelectedNodeId(null);
  }

  function addNode(kind: NodeSpec["kind"], executor?: string) {
    const existingIds = new Set([...ir.nodes, ...ir.finally_nodes].map((n) => n.id));
    let idx = ir.nodes.length + 1;
    let id = `${executor || kind}_${idx}`;
    while (existingIds.has(id)) {
      idx += 1;
      id = `${executor || kind}_${idx}`;
    }
    const nextNode: NodeSpec =
      kind === "agent"
        ? {
            id,
            title: `智能体协作 ${idx}`,
            kind: "agent",
            harness: harnesses[0]?.id || "zhuye",
            model: "mock",
            effort: "medium",
            node_prompt: "按团队规范完成工程任务",
            enabled: true,
            config: {},
            inject_variables: {},
            artifact_outputs: [],
            join_rule: "all_success",
            policy: { max_reworks: 2 },
            ui: { x: 80 + idx * 240, y: 120 },
          }
        : kind === "approval"
          ? {
              id,
              title: `人工审批关口 ${idx}`,
              kind: "approval",
              prompt: "请审核阶段成果并决定放行或驳回",
              enabled: true,
              config: {},
              inject_variables: {},
              artifact_outputs: [],
              join_rule: "all_success",
              policy: {},
              ui: { x: 80 + idx * 240, y: 120 },
            }
          : kind === "sub_flow"
            ? {
                id,
                title: `子工作流 ${idx}`,
                kind: "sub_flow",
                workflow_ref: workflows[0]?.key || "",
                enabled: true,
                config: {},
                inject_variables: {},
                artifact_outputs: [],
                join_rule: "all_success",
                policy: {},
                ui: { x: 80 + idx * 240, y: 120 },
              }
            : kind === "discussion"
              ? {
                  id,
                  title: `多子代理评议 ${idx}`,
                  kind: "discussion",
                  topic: "评估需求是否需要创建或迭代项目专属工具",
                  mode: "concurrent",
                  max_rounds: 3,
                  consensus_window: 1,
                  verdict_artifact: "artifacts/council_verdict.json",
                  output_artifact: "artifacts/discussion_transcript.md",
                  enabled: true,
                  config: {},
                  inject_variables: {},
                  artifact_outputs: [],
                  join_rule: "all_success",
                  policy: {},
                  ui: { x: 80 + idx * 240, y: 120 },
                }
              : kind === "join"
              ? {
                  id,
                  title: `分支汇合 ${idx}`,
                  kind: "join",
                  enabled: true,
                  config: {},
                  inject_variables: {},
                  artifact_outputs: [],
                  join_rule: "none_failed_min_one_success",
                  policy: {},
                  ui: { x: 80 + idx * 240, y: 120 },
                }
              : {
                  id,
                  title: `${executor || "shell"} 任务 ${idx}`,
                  kind: "task",
                  executor: executor || "shell",
                  enabled: true,
                  config:
                    executor === "http"
                      ? { method: "GET", url: "https://example.com/health" }
                      : executor === "git"
                        ? { action: "status" }
                        : executor === "transform"
                          ? { expression: "inputs" }
                          : { command: "echo step ok" },
                  inject_variables: {},
                  artifact_outputs: [],
                  join_rule: "all_success",
                  policy: {},
                  ui: { x: 80 + idx * 240, y: 120 },
                };
    commitIr((prev) => ({ ...prev, nodes: [...prev.nodes, nextNode] }));
    setSelectedNodeId(id);
  }

  function handleConnectEdge(conn: Connection) {
    if (!conn.source || !conn.target) return;
    const src = conn.source.replace(/^finally::/, "");
    const tgt = conn.target.replace(/^finally::/, "");
    if (src === tgt) return;
    commitIr((prev) => ({
      ...prev,
      edges: [...prev.edges, { id: `e_${src}_${tgt}_${Date.now()}`, source: src, target: tgt, condition: { type: "on_success" } }],
    }));
  }

  const handleMoveNodes = useCallback(
    (moved: Node<FlowNodeData>[]) => {
      commitIr((prev) => syncPositionsToIr(prev, moved));
    },
    [commitIr],
  );

  // 键盘快捷键：Del 删除节点/边；Cmd/Ctrl+Z 撤销；Cmd/Ctrl+Shift+Z 重做
  const stateRef = useRef({
    selectedNodeId,
    selectedEdgeId,
    deleteSelectedNode,
    handleUndo,
    handleRedo,
  });
  stateRef.current = { selectedNodeId, selectedEdgeId, deleteSelectedNode, handleUndo, handleRedo };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput = target && ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "z" && !inInput) {
        e.preventDefault();
        if (e.shiftKey) stateRef.current.handleRedo();
        else stateRef.current.handleUndo();
        return;
      }
      if (e.key !== "Delete" && e.key !== "Backspace") return;
      if (inInput) return;
      const cur = stateRef.current;
      if (cur.selectedNodeId) {
        e.preventDefault();
        cur.deleteSelectedNode();
      } else if (cur.selectedEdgeId) {
        e.preventDefault();
        commitIr((prev) => ({
          ...prev,
          edges: prev.edges.filter((ed, i) => (ed.id || `edge_${i}`) !== cur.selectedEdgeId),
        }));
        setSelectedEdgeId(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [commitIr]);

  const sandbox = ir.sandbox || { mode: "ephemeral", driver: "auto" };
  const updateSandbox = (patch: Partial<SandboxSpec>) =>
    commitIr((prev) => ({ ...prev, sandbox: { ...(prev.sandbox || { mode: "ephemeral", driver: "auto" }), ...patch } }));

  const persistentList = sandboxes.filter((s) => s.mode === "persistent");

  return (
    <div style={{ display: "grid", gap: "0.75rem" }}>
      {/* 主控工具栏 */}
      <div className="zf-card" style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center" }}>
        <select
          className="zf-select"
          style={{ width: 235 }}
          value={selectedWfId}
          onChange={(e) => {
            const wf = workflows.find((w) => w.id === e.target.value);
            if (wf) selectWorkflow(wf);
            else {
              setSelectedWfId("");
              setIrDirect(STARTER_PRESETS[0].ir, true);
              setTomlSrc("");
              setDirty(false);
            }
          }}
        >
          <option value="">-- 新建草稿 --</option>
          {workflows.map((w) => (
            <option key={w.id} value={w.id}>
              {w.is_blueprint ? `[蓝图] ${w.name}` : w.name} (v{w.current_revision})
            </option>
          ))}
        </select>

        {dirty && (
          <span className="zf-badge" style={{ borderColor: "var(--status-warning)", color: "var(--status-warning)" }}>
            ● 未保存
          </span>
        )}

        <button className="zf-btn" onClick={() => setShowStarterModal(true)}>
          <IconSparkles size={13} /> 模板新建
        </button>

        <button className="zf-btn" disabled={past.length === 0} onClick={handleUndo} title="Undo (⌘Z)">
          <IconUndo size={13} /> {dict.undo}
        </button>
        <button className="zf-btn" disabled={future.length === 0} onClick={handleRedo} title="Redo (⌘⇧Z)">
          <IconRedo size={13} /> {dict.redo}
        </button>

        <button className={`zf-btn ${viewMode === "split" ? "zf-btn-primary" : ""}`} onClick={() => { setViewMode("split"); void syncFromCanvas(ir); }}>
          {dict.splitTab}
        </button>
        <button className={`zf-btn ${viewMode === "canvas" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("canvas")}>
          {dict.canvasTab}
        </button>
        <button className={`zf-btn ${viewMode === "toml" ? "zf-btn-primary" : ""}`} onClick={() => { setViewMode("toml"); void syncFromCanvas(ir); }}>
          {dict.tomlTab}
        </button>
        <button className={`zf-btn ${viewMode === "preflight" ? "zf-btn-primary" : ""}`} onClick={() => void validateCurrent()}>
          {dict.preflightTab}
        </button>

        <button className="zf-btn" onClick={() => commitIr((prev) => autoLayoutWorkflowIr(prev))}>
          {dict.autoLayout}
        </button>
        <button className="zf-btn" onClick={() => setShowSettings(true)}>
          工作流设置{ir.manager?.enabled ? " · 管理Agent✓" : ""}
        </button>
        <button className="zf-btn" disabled={busy} onClick={() => void saveWorkflow(false)}>
          {dict.saveDraft}
        </button>
        <button className="zf-btn zf-btn-primary" disabled={busy} onClick={() => void saveWorkflow(true)}>
          <IconCheck size={13} /> {dict.publish}
        </button>
        <button className="zf-btn" onClick={() => setShowPackageModal(true)}>
          {dict.pkgImportBtn}
        </button>
        {selectedWfId && (
          <>
            <button className="zf-btn" onClick={() => void handleExportPackage()}>
              {dict.pkgExportBtn}
            </button>
            <button className="zf-btn" onClick={() => setShowRevisions((s) => !s)}>
              修订 ({revisions.length})
            </button>
            <button className="zf-btn zf-btn-danger" onClick={() => void handleDeleteWorkflow()}>
              <IconTrash size={13} />
            </button>
          </>
        )}
      </div>

      {/* 只读系统蓝图提示条 */}
      {selectedWfRecord?.is_blueprint && (
        <div
          className="zf-card"
          style={{
            borderColor: "var(--accent-amber)",
            background: "var(--accent-amber-soft)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
            flexWrap: "wrap",
          }}
        >
          <span style={{ fontSize: "0.84rem" }}>
            当前查看的是只读平台标准蓝图 <code>{selectedWfRecord.key}</code>，支持一键继承派生至当前项目进行二次编排。
          </span>
          <button className="zf-btn zf-btn-primary" onClick={() => void handleCloneToProject()}>
            {dict.cloneExtends}
          </button>
        </div>
      )}

      {/* 节点画板 + Run 触发栏 */}
      <div className="zf-card" style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
        <span style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>添加节点：</span>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("task", "shell")}><IconPlus size={12} /> Shell</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("task", "git")}><IconPlus size={12} /> Git</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("task", "http")}><IconPlus size={12} /> HTTP</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("task", "transform")}><IconPlus size={12} /> Transform</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("agent")}><IconPlus size={12} /> Agent</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("approval")}><IconPlus size={12} /> Approval</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("sub_flow")}><IconPlus size={12} /> SubFlow</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("discussion")}><IconPlus size={12} /> Council</button>
        <button className="zf-btn" style={{ fontSize: "0.77rem", padding: "0.28rem 0.6rem" }} onClick={() => addNode("join")}><IconPlus size={12} /> Join</button>

        <div style={{ marginLeft: "auto", display: "flex", gap: "0.4rem", flexWrap: "wrap", alignItems: "center" }}>
          <select className="zf-select" style={{ width: 155 }} value={runRepoId} onChange={(e) => setRunRepoId(e.target.value)}>
            <option value="">无绑定 Git 仓库</option>
            {repositories.map((rp) => (
              <option key={rp.id} value={rp.id}>{rp.name}</option>
            ))}
          </select>
          <input className="zf-input" style={{ width: 95 }} placeholder="base" value={runBaseBranch} onChange={(e) => setRunBaseBranch(e.target.value)} />
          <input className="zf-input" style={{ width: 115 }} placeholder="work 分支" value={runWorkBranch} onChange={(e) => setRunWorkBranch(e.target.value)} />
          <input className="zf-input" style={{ width: 145 }} value={inputsJson} onChange={(e) => setInputsJson(e.target.value)} placeholder='{"key":"val"}' />
          {(() => {
            const blockingIssues = (preflight?.issues ?? []).filter((it) => it.severity === "error");
            const isBlocked = blockingIssues.length > 0;
            const blockReason = isBlocked
              ? `存在 ${blockingIssues.length} 项预检阻断错误：${blockingIssues.slice(0, 2).map((i) => i.message).join("；")}`
              : undefined;
            return (
              <button
                className="zf-btn zf-btn-primary"
                disabled={busy}
                aria-disabled={isBlocked || undefined}
                title={blockReason}
                style={isBlocked ? { opacity: 0.65 } : undefined}
                onClick={() => {
                  if (isBlocked) {
                    setViewMode("preflight");
                    ui.error(blockReason || "请先修复预检阻断项");
                    return;
                  }
                  void triggerRun();
                }}
              >
                <IconPlay size={13} /> {dict.triggerRun}
                {isBlocked ? ` (${blockingIssues.length})` : ""}
              </button>
            );
          })()}
        </div>
      </div>

      {/* 沙箱策略快捷条 */}
      <div className="zf-card" style={{ display: "flex", gap: "0.55rem", flexWrap: "wrap", alignItems: "center", fontSize: "0.82rem" }}>
        <strong>沙箱：</strong>
        <select className="zf-select" style={{ width: 145 }} value={sandbox.mode || "ephemeral"} onChange={(e) => updateSandbox({ mode: e.target.value as SandboxSpec["mode"] })}>
          <option value="ephemeral">{dict.sandboxEphemeral}</option>
          <option value="persistent">{dict.sandboxPersistent}</option>
        </select>
        <select className="zf-select" style={{ width: 140 }} value={sandbox.driver} onChange={(e) => updateSandbox({ driver: e.target.value })}>
          <option value="auto">auto (自动优选)</option>
          <option value="os_sandbox">os_sandbox (Seatbelt/Landlock)</option>
          <option value="docker">docker (容器强隔离)</option>
          <option value="gvisor">gvisor (runsc 四级快照)</option>
          <option value="cow">cow (写时复制)</option>
          <option value="passthrough">passthrough (直通)</option>
        </select>
        {sandbox.mode === "persistent" && (
          <select className="zf-select" style={{ width: 175 }} value={sandbox.sandbox_ref || ""} onChange={(e) => updateSandbox({ sandbox_ref: e.target.value || null })}>
            <option value="">自动绑定项目常驻沙盒</option>
            {persistentList.map((s) => (
              <option key={s.id} value={s.key}>{s.name} ({s.status})</option>
            ))}
          </select>
        )}
        <input className="zf-input" style={{ width: 145 }} placeholder="镜像 alpine:latest" value={sandbox.image || ""} onChange={(e) => updateSandbox({ image: e.target.value || null })} />
        <input
          className="zf-input"
          style={{ width: 195 }}
          placeholder="外网白名单域名(逗号分隔)"
          value={(sandbox.allowed_domains || []).join(",")}
          onChange={(e) => updateSandbox({ allowed_domains: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
        />
      </div>

      {showRevisions && revisions.length > 0 && (
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong style={{ fontSize: "0.86rem" }}>版本历史与行级 Diff 对比</strong>
            <button className="zf-btn" style={{ fontSize: "0.75rem" }} onClick={() => setShowRevisions(false)}>收起</button>
          </div>
          <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
            {revisions.slice(0, 12).map((rev) => (
              <div key={rev.id} style={{ display: "flex", gap: 4 }}>
                <button
                  className={`zf-btn ${compareRev?.id === rev.id ? "zf-btn-primary" : ""}`}
                  style={{ fontSize: "0.75rem", padding: "0.25rem 0.55rem" }}
                  onClick={() => setCompareRev(compareRev?.id === rev.id ? null : rev)}
                >
                  查看 v{rev.revision}
                </button>
                <button
                  className="zf-btn"
                  style={{ fontSize: "0.75rem", padding: "0.25rem 0.55rem" }}
                  onClick={() => void handleRestoreRevision(rev.revision)}
                >
                  恢复
                </button>
              </div>
            ))}
          </div>
          {compareRev && (
            <div style={{ borderTop: "1px solid var(--border-subtle)", paddingTop: 8 }}>
              <div style={{ fontSize: "0.78rem", color: "var(--text-muted)", marginBottom: 6 }}>
                历史版本 v{compareRev.revision} ({new Date(compareRev.created_at).toLocaleString()}) 与当前工作副本差异：
              </div>
              <DiffViewer
                diffText={buildSimpleLineDiff(compareRev.source_toml, tomlSrc, `${ir.key}.toml`)}
              />
            </div>
          )}
        </div>
      )}

      {viewMode === "preflight" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong>配置自检 & 拓扑预检报告</strong>
            <span className="zf-badge" style={{ borderColor: preflight?.ready ? "var(--status-success)" : "var(--status-warning)" }}>
              {preflight?.ready ? "READY" : "NEEDS ATTENTION"}
            </span>
          </div>
          {(!preflight || preflight.issues.length === 0) ? (
            <div style={{ fontSize: "0.84rem", color: "var(--status-success)" }}>
              ✓ 图拓扑、节点 Executor/Harness 引用及沙箱配置均已通过检验，可直接运行。
            </div>
          ) : (
            <div style={{ display: "grid", gap: 6 }}>
              {preflight.issues.map((it, idx) => (
                <button
                  type="button"
                  key={idx}
                  onClick={() => {
                    if (it.node_id) {
                      const inFinally = ir.finally_nodes.some((n) => n.id === it.node_id);
                      setSelectedNodeId(inFinally ? `finally::${it.node_id}` : it.node_id);
                      setViewMode("split");
                    }
                  }}
                  style={{
                    width: "100%",
                    textAlign: "left",
                    padding: "0.55rem 0.75rem",
                    borderRadius: 6,
                    border: it.severity === "error" ? "1px solid var(--status-danger)" : "1px solid var(--border-subtle)",
                    background: "var(--bg-subtle)",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 8,
                    cursor: it.node_id ? "pointer" : "default",
                    color: "var(--text-primary)",
                  }}
                >
                  <div style={{ fontSize: "0.82rem", display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                    <span
                      className="zf-badge"
                      style={
                        it.severity === "error"
                          ? { color: "var(--status-danger)", borderColor: "var(--status-danger)" }
                          : { color: "var(--status-warning)", borderColor: "var(--status-warning)" }
                      }
                    >
                      {it.severity}
                    </span>
                    {it.code && (
                      <code className="zf-badge" style={{ fontFamily: "var(--font-mono)", fontSize: "0.7rem" }}>
                        {it.code}
                      </code>
                    )}
                    {it.field_path && (
                      <code style={{ fontFamily: "var(--font-mono)", fontSize: "0.72rem", color: "var(--text-muted)" }}>
                        {it.field_path}
                      </code>
                    )}
                    <strong>{it.key}</strong>
                    <span>· {it.message}</span>
                  </div>
                  {it.node_id && (
                    <span className="zf-badge" style={{ fontSize: "0.72rem", color: "var(--accent-amber)", flexShrink: 0 }}>
                      定位 #{it.node_id} →
                    </span>
                  )}
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {/* 画布 + TOML 双向编排核心区 */}
      {viewMode !== "preflight" && (
        <div style={{ display: "grid", gridTemplateColumns: viewMode === "split" ? "1.2fr 0.8fr" : "1fr", gap: "0.75rem" }}>
          {viewMode !== "toml" && (
            <FlowCanvas
              ir={ir}
              selectedNodeId={selectedNodeId}
              selectedEdgeId={selectedEdgeId}
              onSelectNode={setSelectedNodeId}
              onSelectEdge={setSelectedEdgeId}
              onConnectEdge={handleConnectEdge}
              onMoveNodes={handleMoveNodes}
              height={460}
            />
          )}

          {viewMode !== "canvas" && (
            <div className="zf-card" style={{ display: "flex", flexDirection: "column", gap: "0.5rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong style={{ fontSize: "0.86rem" }}>TOML 编排源码（支持 extends 增量派生）</strong>
                <button className="zf-btn" style={{ fontSize: "0.76rem" }} onClick={() => void validateCurrent()}>
                  从 TOML 刷新画布 & 校验
                </button>
              </div>
              <textarea
                className="zf-textarea"
                style={{ fontFamily: "var(--font-mono)", fontSize: "0.78rem", minHeight: 400, lineHeight: 1.5 }}
                value={tomlSrc}
                onChange={(e) => {
                  setTomlSrc(e.target.value);
                  setLastEditSource("toml");
                  setDirty(true);
                }}
              />
            </div>
          )}
        </div>
      )}

      <StudioPinDebugPanel workflowId={selectedWfId || null} selectedNodeId={rawSelectedNodeId} />

      <WorkflowInspectorDrawer
        ir={ir}
        selectedNode={selectedNode}
        selectedEdge={selectedEdge}
        isFinallySelected={isFinallySelected}
        roles={roles}
        harnesses={harnesses}
        workflows={workflows}
        allNodeIds={ir.nodes.map((n) => n.id)}
        edges={ir.edges}
        onPatchNode={patchSelectedNode}
        onRenameNodeId={renameSelectedNodeId}
        onOpenModelSettings={onOpenModelSettings}
        onToggleFinally={() => {
          if (!rawSelectedNodeId) return;
          commitIr((prev) => {
            if (isFinallySelected) {
              const target = prev.finally_nodes.find((n) => n.id === rawSelectedNodeId);
              if (!target) return prev;
              return { ...prev, finally_nodes: prev.finally_nodes.filter((n) => n.id !== rawSelectedNodeId), nodes: [...prev.nodes, target] };
            }
            const target = prev.nodes.find((n) => n.id === rawSelectedNodeId);
            if (!target) return prev;
            return { ...prev, nodes: prev.nodes.filter((n) => n.id !== rawSelectedNodeId), finally_nodes: [...prev.finally_nodes, target] };
          });
          setSelectedNodeId(null);
        }}
        onDeleteNode={deleteSelectedNode}
        onPatchEdge={(cond: EdgeCondition) => {
          if (!selectedEdgeId) return;
          commitIr((prev) => ({
            ...prev,
            edges: prev.edges.map((e, i) => ((e.id || `edge_${i}`) === selectedEdgeId ? { ...e, condition: cond } : e)),
          }));
        }}
        onDeleteEdge={() => {
          if (!selectedEdgeId) return;
          commitIr((prev) => ({
            ...prev,
            edges: prev.edges.filter((e, i) => (e.id || `edge_${i}`) !== selectedEdgeId),
          }));
          setSelectedEdgeId(null);
        }}
      />

      {/* 模板新建向导弹窗 */}
      {showStarterModal && (
        <div className="zf-modal-backdrop" onClick={() => setShowStarterModal(false)}>
          <div className="zf-card" style={{ width: "min(620px, 94vw)", display: "grid", gap: 12 }} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>选择工作流起点模板</strong>
              <button className="zf-btn" onClick={() => setShowStarterModal(false)}><IconX size={13} /></button>
            </div>
            {STARTER_PRESETS.map((preset) => (
              <div key={preset.id} className="zf-card" style={{ background: "var(--bg-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12 }}>
                <div>
                  <div style={{ fontWeight: 600, fontSize: "0.88rem" }}>{preset.title}</div>
                  <div style={{ fontSize: "0.78rem", color: "var(--text-muted)", marginTop: 3 }}>{preset.desc}</div>
                </div>
                <button
                  className="zf-btn zf-btn-primary"
                  onClick={() => {
                    setSelectedWfId("");
                    commitIr(preset.ir);
                    setShowStarterModal(false);
                    void syncFromCanvas(preset.ir);
                  }}
                >
                  使用此模板
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* 工作流高级设置弹窗 */}
      {showSettings && (
        <div className="zf-modal-backdrop" onClick={() => setShowSettings(false)}>
          <div className="zf-card" style={{ width: "min(680px, 94vw)", maxHeight: "88vh", overflowY: "auto", display: "grid", gap: 12 }} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>工作流元信息、预览与运行策略设置</strong>
              <button className="zf-btn" onClick={() => setShowSettings(false)}><IconX size={13} /> 完成</button>
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>Workflow Key</span>
                <input className="zf-input" value={ir.key} onChange={(e) => commitIr((p) => ({ ...p, key: e.target.value }))} />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>名称</span>
                <input className="zf-input" value={ir.name} onChange={(e) => commitIr((p) => ({ ...p, name: e.target.value }))} />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>指标分类 (metric_category)</span>
                <input className="zf-input" placeholder="feature / bugfix / ops" value={ir.metadata?.metric_category || ""} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), metric_category: e.target.value || null } }))} />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>角色泳道 (sop_lane)</span>
                <input className="zf-input" placeholder="frontend / backend / qa" value={ir.metadata?.sop_lane || ""} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), sop_lane: e.target.value || null } }))} />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>父蓝图继承 extends</span>
                <input className="zf-input" placeholder="可选，例如 standard-dev-sop" value={ir.extends || ""} onChange={(e) => commitIr((p) => ({ ...p, extends: e.target.value || null }))} />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>执行池策略 (execution_pool)</span>
                <select className="zf-select" value={ir.metadata?.execution_pool || "auto"} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), execution_pool: e.target.value } }))}>
                  <option value="auto">auto</option>
                  <option value="cloud">cloud</option>
                  <option value="runner">runner</option>
                </select>
              </label>
            </div>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>说明</span>
              <textarea className="zf-textarea" rows={2} value={ir.description} onChange={(e) => commitIr((p) => ({ ...p, description: e.target.value }))} />
            </label>
            <div style={{ padding: 10, borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: 8 }}>
              <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.82rem", fontWeight: 600 }}>
                <input
                  type="checkbox"
                  checked={Boolean(ir.metadata?.preview?.enabled)}
                  onChange={(e) =>
                    commitIr((p) => ({
                      ...p,
                      metadata: {
                        ...(p.metadata || {}),
                        preview: e.target.checked
                          ? { enabled: true, node_id: p.nodes[p.nodes.length - 1]?.id || "", source_path: "dist", index_file: "index.html", spa_fallback: true }
                          : { enabled: false },
                      },
                    }))
                  }
                />
                运行完成后自动发布前端静态产物预览站点
              </label>
              {ir.metadata?.preview?.enabled && (
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6 }}>
                  <input className="zf-input" placeholder="构建目录 (dist)" value={ir.metadata.preview.source_path || "dist"} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), preview: { ...(p.metadata?.preview || {}), source_path: e.target.value } } }))} />
                  <input className="zf-input" placeholder="入口 (index.html)" value={ir.metadata.preview.index_file || "index.html"} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), preview: { ...(p.metadata?.preview || {}), index_file: e.target.value } } }))} />
                  <input className="zf-input" placeholder="产出节点 ID" value={ir.metadata.preview.node_id || ""} onChange={(e) => commitIr((p) => ({ ...p, metadata: { ...(p.metadata || {}), preview: { ...(p.metadata?.preview || {}), node_id: e.target.value } } }))} />
                </div>
              )}
            </div>
            <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem" }}>
              <input
                type="checkbox"
                checked={Boolean(sandbox.isolated_workspace)}
                onChange={(e) => updateSandbox({ isolated_workspace: e.target.checked })}
              />
              每次运行启用独立 Git Worktree / 隔离沙箱工作区 (isolated_workspace)
            </label>
            <ManagerSpecEditor
              value={ir.manager}
              roles={roles}
              harnesses={harnesses}
              onChange={(next) => commitIr((p) => ({ ...p, manager: next }))}
            />
          </div>
        </div>
      )}
      {showPackageModal && (
        <WorkflowPackageModal
          dict={dict}
          projectId={activeProjectId}
          onClose={() => setShowPackageModal(false)}
          onImported={(wfId) => {
            setSelectedWfId(wfId);
            onRefresh();
          }}
        />
      )}
    </div>
  );
}
