import { useCallback, useEffect, useRef, useState } from "react";
import type { Connection, Node } from "@xyflow/react";
import { flowApi } from "../api/client";
import { FlowCanvas } from "../components/FlowCanvas";
import { WorkflowInspectorDrawer } from "../components/WorkflowInspectorDrawer";
import type { I18nDict } from "../i18n/translations";
import { autoLayoutWorkflowIr, syncPositionsToIr, type FlowNodeData } from "../studio/graphCodec";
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

const STARTER_IR: WorkflowIr = {
  schema_version: "v1",
  key: "custom-sop",
  name: "自定义 Task × Agent 工作流",
  description: "支持可视化画布与 TOML 双向同步",
  metadata: {},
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
  edges: [
    {
      id: "e_plan_verify",
      source: "plan",
      target: "verify",
      condition: { type: "on_success" },
    },
  ],
  finally_nodes: [],
};

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
  roles: AgentRoleRow[];
  harnesses: HarnessDescriptor[];
  sandboxes: SandboxRecord[];
  repositories: RepositoryRecord[];
  onRefresh: () => void;
  onRunStarted: (runId: string) => void;
}

export function StudioPage({
  dict,
  activeProjectId,
  workflows,
  roles,
  harnesses,
  sandboxes,
  repositories,
  onRefresh,
  onRunStarted,
}: Props) {
  const [viewMode, setViewMode] = useState<"split" | "canvas" | "toml">("split");
  const [selectedWfId, setSelectedWfId] = useState<string>("");
  const [ir, setIr] = useState<WorkflowIr>(STARTER_IR);
  const [tomlSrc, setTomlSrc] = useState<string>("");
  const [revisions, setRevisions] = useState<WorkflowRevisionRecord[]>([]);
  const [showRevisions, setShowRevisions] = useState(false);

  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);
  const [preflight, setPreflight] = useState<PreflightReport | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);

  const [inputsJson, setInputsJson] = useState<string>("{}");
  const [runRepoId, setRunRepoId] = useState<string>("");
  const [runBaseBranch, setRunBaseBranch] = useState<string>("");
  const [runWorkBranch, setRunWorkBranch] = useState<string>("");

  const irRef = useRef<WorkflowIr>(ir);
  irRef.current = ir;

  useEffect(() => {
    if (!selectedWfId && workflows.length > 0) {
      const first = workflows[0];
      setSelectedWfId(first.id);
      setIr(first.resolved_ir);
      setTomlSrc(first.source_toml);
    }
  }, [workflows, selectedWfId]);

  function selectWorkflow(wf: WorkflowRecord) {
    setSelectedWfId(wf.id);
    setIr(wf.resolved_ir);
    setTomlSrc(wf.source_toml);
    setSelectedNodeId(null);
    setSelectedEdgeId(null);
    setPreflight(null);
    setStatusMsg(null);
    void flowApi
      .getWorkflowDetail(wf.id)
      .then((d) => setRevisions(d.revisions || []))
      .catch(() => setRevisions([]));
  }

  async function validateFromCanvas(nextIr: WorkflowIr) {
    try {
      const [valRes, extPref] = await Promise.all([
        flowApi.validateWorkflow({ project_id: activeProjectId, ir: nextIr }),
        flowApi.preflightInline({ project_id: activeProjectId, ir: nextIr }).catch(() => null),
      ]);
      setTomlSrc(valRes.canonical_toml);
      const latestPositions = new Map(irRef.current.nodes.filter((n) => n.ui).map((n) => [n.id, n.ui!]));
      const latestFinallyPositions = new Map(
        irRef.current.finally_nodes.filter((n) => n.ui).map((n) => [n.id, n.ui!]),
      );
      setIr({
        ...valRes.resolved_ir,
        nodes: valRes.resolved_ir.nodes.map((n) => ({
          ...n,
          ui: latestPositions.get(n.id) ?? n.ui ?? null,
        })),
        finally_nodes: valRes.resolved_ir.finally_nodes.map((n) => ({
          ...n,
          ui: latestFinallyPositions.get(n.id) ?? n.ui ?? null,
        })),
      });
      setPreflight(extPref ?? valRes.preflight);
      setStatusMsg("画布与 TOML 已同步通过图拓扑及全量预检");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function validateFromToml() {
    setStatusMsg(null);
    try {
      const res = await flowApi.validateWorkflow({
        project_id: activeProjectId,
        source_toml: tomlSrc,
      });
      const extPref = await flowApi
        .preflightInline({ project_id: activeProjectId, source_toml: tomlSrc })
        .catch(() => res.preflight);
      setIr(res.resolved_ir);
      setPreflight(extPref);
      setStatusMsg("TOML 解析、继承展开与图校验通过");
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function saveWorkflow(publish: boolean) {
    if (!activeProjectId) {
      setStatusMsg("请先在顶部或总览页选择一个项目空间后再保存");
      return;
    }
    try {
      const payload =
        viewMode === "toml" && tomlSrc.trim()
          ? { project_id: activeProjectId, source_toml: tomlSrc, publish }
          : { project_id: activeProjectId, ir, publish };
      const saved = await flowApi.saveWorkflow(payload);
      setSelectedWfId(saved.id);
      setIr(saved.resolved_ir);
      setTomlSrc(saved.source_toml);
      setStatusMsg(
        publish
          ? `已发布修订 v${saved.current_revision}`
          : `已保存草稿 v${saved.current_revision}`,
      );
      onRefresh();
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handlePublishCurrent() {
    if (!selectedWfId) return saveWorkflow(true);
    try {
      const pub = await flowApi.publishWorkflow(selectedWfId);
      setIr(pub.resolved_ir);
      setTomlSrc(pub.source_toml);
      setStatusMsg(`工作流已正式发布 v${pub.published_revision}`);
      onRefresh();
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleRestoreRevision(rev: number) {
    if (!selectedWfId) return;
    try {
      const restored = await flowApi.restoreWorkflowRevision(selectedWfId, rev);
      selectWorkflow(restored);
      setStatusMsg(`已恢复至历史修订 v${rev} 并生成新草稿 v${restored.current_revision}`);
      onRefresh();
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleDeleteWorkflow() {
    if (!selectedWfId) return;
    try {
      await flowApi.deleteWorkflow(selectedWfId);
      setSelectedWfId("");
      setIr(STARTER_IR);
      setTomlSrc("");
      setStatusMsg("工作流已删除");
      onRefresh();
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function triggerRun() {
    if (!selectedWfId) {
      setStatusMsg("请先保存工作流再触发运行");
      return;
    }
    try {
      const parsedInputs = JSON.parse(inputsJson || "{}") as Record<string, unknown>;
      const run = await flowApi.triggerRun(selectedWfId, {
        inputs: parsedInputs,
        repository_id: runRepoId || null,
        base_branch: runBaseBranch.trim() || null,
        work_branch: runWorkBranch.trim() || null,
      });
      onRunStarted(run.id);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  function addNode(kind: NodeSpec["kind"], executor?: string) {
    let idx = ir.nodes.length + 1;
    while (ir.nodes.some((n) => n.id === `${kind}_${idx}`)) idx++;
    const id = `${kind}_${idx}`;
    const node: NodeSpec = {
      id,
      title: kind === "task" ? `${executor || "shell"} 任务` : kind === "agent" ? "AI 协作节点" : kind,
      kind,
      executor: kind === "task" ? executor || "shell" : undefined,
      harness: kind === "agent" ? "zhuye" : undefined,
      model: kind === "agent" ? "mock" : undefined,
      node_prompt: kind === "agent" ? "完成本阶段任务" : undefined,
      prompt: kind === "approval" ? "请确认当前阶段输出" : undefined,
      config: kind === "task" && executor === "shell" ? { command: "echo step" } : {},
      inject_variables: {},
      artifact_outputs: [],
      enabled: true,
      join_rule: "all_success",
      policy: {},
      ui: { x: ir.nodes.length * 240 + 40, y: 80 },
    };
    const next = { ...ir, nodes: [...ir.nodes, node] };
    setIr(next);
    setSelectedNodeId(id);
    setSelectedEdgeId(null);
    void validateFromCanvas(next);
  }

  const handleConnectEdge = useCallback(
    (conn: Connection) => {
      if (!conn.source || !conn.target) return;
      const cur = irRef.current;
      const eid = `e_${conn.source}_${conn.target}_${Date.now()}`;
      const next: WorkflowIr = {
        ...cur,
        edges: [
          ...cur.edges,
          {
            id: eid,
            source: conn.source,
            target: conn.target,
            condition: { type: "on_success" as const },
          },
        ],
      };
      setIr(next);
      setSelectedEdgeId(eid);
      setSelectedNodeId(null);
      void validateFromCanvas(next);
    },
    [activeProjectId],
  );

  const handleMoveNodes = useCallback((rfNodes: Node<FlowNodeData>[]) => {
    setIr((prev) => syncPositionsToIr(prev, rfNodes));
  }, []);

  const isFinallySelected = Boolean(selectedNodeId?.startsWith("finally::"));
  const rawNodeId = isFinallySelected ? selectedNodeId!.slice("finally::".length) : selectedNodeId;
  const selectedNode = isFinallySelected
    ? ir.finally_nodes.find((n) => n.id === rawNodeId) || null
    : ir.nodes.find((n) => n.id === rawNodeId) || null;
  const selectedEdge =
    selectedEdgeId
      ? ir.edges.find((e, idx) => (e.id || `edge_${idx}`) === selectedEdgeId) || null
      : null;

  const deleteSelectedNode = useCallback(() => {
    if (!rawNodeId) return;
    setIr((prev) => ({
      ...prev,
      nodes: prev.nodes.filter((n) => n.id !== rawNodeId),
      finally_nodes: prev.finally_nodes.filter((n) => n.id !== rawNodeId),
      edges: prev.edges.filter((e) => e.source !== rawNodeId && e.target !== rawNodeId),
    }));
    setSelectedNodeId(null);
  }, [rawNodeId]);

  const deleteSelectedEdge = useCallback(() => {
    if (!selectedEdgeId) return;
    setIr((prev) => ({
      ...prev,
      edges: prev.edges.filter((e, idx) => (e.id || `edge_${idx}`) !== selectedEdgeId),
    }));
    setSelectedEdgeId(null);
  }, [selectedEdgeId]);

  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key !== "Delete" && ev.key !== "Backspace") return;
      const tag = (document.activeElement?.tagName || "").toUpperCase();
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (selectedEdgeId) {
        ev.preventDefault();
        deleteSelectedEdge();
      } else if (rawNodeId) {
        ev.preventDefault();
        deleteSelectedNode();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedEdgeId, rawNodeId, deleteSelectedEdge, deleteSelectedNode]);

  const persistentSandboxes = sandboxes.filter(
    (s) => s.mode === "persistent" && s.status !== "destroyed",
  );
  const currentSandbox: SandboxSpec = ir.sandbox || { mode: "ephemeral", driver: "auto" };

  function patchSandbox(patch: Partial<SandboxSpec>) {
    setIr((prev) => ({
      ...prev,
      sandbox: {
        mode: "ephemeral",
        driver: "auto",
        ...prev.sandbox,
        ...patch,
      },
    }));
  }

  function patchSelectedNode(patch: Partial<NodeSpec>) {
    if (!selectedNode) return;
    setIr((prev) => ({
      ...prev,
      nodes: isFinallySelected
        ? prev.nodes
        : prev.nodes.map((n) => (n.id === selectedNode.id ? { ...n, ...patch } : n)),
      finally_nodes: isFinallySelected
        ? prev.finally_nodes.map((n) => (n.id === selectedNode.id ? { ...n, ...patch } : n))
        : prev.finally_nodes,
    }));
  }

  function toggleSelectedFinally() {
    if (!selectedNode) return;
    if (isFinallySelected) {
      setIr((prev) => ({
        ...prev,
        finally_nodes: prev.finally_nodes.filter((n) => n.id !== selectedNode.id),
        nodes: [...prev.nodes, selectedNode],
      }));
      setSelectedNodeId(selectedNode.id);
    } else {
      setIr((prev) => ({
        ...prev,
        nodes: prev.nodes.filter((n) => n.id !== selectedNode.id),
        edges: prev.edges.filter((e) => e.source !== selectedNode.id && e.target !== selectedNode.id),
        finally_nodes: [...prev.finally_nodes, selectedNode],
      }));
      setSelectedNodeId(`finally::${selectedNode.id}`);
    }
  }

  function patchSelectedEdge(cond: EdgeCondition) {
    if (!selectedEdgeId) return;
    setIr((prev) => ({
      ...prev,
      edges: prev.edges.map((e, idx) =>
        (e.id || `edge_${idx}`) === selectedEdgeId ? { ...e, condition: cond } : e,
      ),
    }));
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <div style={{ display: "flex", gap: "0.45rem", alignItems: "center", flexWrap: "wrap" }}>
          <select
            className="zf-select"
            style={{ width: 240 }}
            value={selectedWfId}
            onChange={(e) => {
              const found = workflows.find((w) => w.id === e.target.value);
              if (found) selectWorkflow(found);
              else {
                setSelectedWfId("");
                setIr(STARTER_IR);
                setTomlSrc("");
              }
            }}
          >
            <option value="">-- 新建空白工作流 --</option>
            {workflows.map((w) => (
              <option key={w.id} value={w.id}>
                {w.is_blueprint ? "[蓝图] " : ""}
                {w.name} ({w.key}) v{w.current_revision}
              </option>
            ))}
          </select>
          <button className={`zf-btn ${viewMode === "split" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("split")}>{dict.splitTab}</button>
          <button className={`zf-btn ${viewMode === "canvas" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("canvas")}>{dict.canvasTab}</button>
          <button className={`zf-btn ${viewMode === "toml" ? "zf-btn-primary" : ""}`} onClick={() => setViewMode("toml")}>{dict.tomlTab}</button>
          <button className="zf-btn" onClick={() => setIr((prev) => autoLayoutWorkflowIr(prev))}>{dict.autoLayout}</button>
        </div>

        <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
          <button className="zf-btn" onClick={() => (viewMode === "toml" ? validateFromToml() : validateFromCanvas(ir))}>
            {dict.validate}
          </button>
          <button className="zf-btn" onClick={() => saveWorkflow(false)}>{dict.saveDraft}</button>
          <button className="zf-btn zf-btn-primary" onClick={handlePublishCurrent}>{dict.publish}</button>
          {selectedWfId && (
            <>
              <button className="zf-btn" onClick={() => setShowRevisions((v) => !v)}>
                修订 ({revisions.length})
              </button>
              <button className="zf-btn zf-btn-danger" onClick={handleDeleteWorkflow}>删除</button>
            </>
          )}
        </div>
      </div>

      {showRevisions && revisions.length > 0 && (
        <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
          <strong style={{ fontSize: "0.84rem" }}>历史修订回滚：</strong>
          {revisions.map((r) => (
            <button key={r.id} className="zf-btn" style={{ fontSize: "0.78rem" }} onClick={() => handleRestoreRevision(r.revision)}>
              恢复 v{r.revision} ({r.created_at.slice(0, 16)})
            </button>
          ))}
        </div>
      )}

      <div className="zf-card" style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
          <button className="zf-btn" onClick={() => addNode("task", "shell")}>+ Shell</button>
          <button className="zf-btn" onClick={() => addNode("task", "git")}>+ Git</button>
          <button className="zf-btn" onClick={() => addNode("task", "http")}>+ HTTP</button>
          <button className="zf-btn" onClick={() => addNode("agent")}>+ Agent</button>
          <button className="zf-btn" onClick={() => addNode("approval")}>+ Approval</button>
          <button className="zf-btn" onClick={() => addNode("join")}>+ Join</button>
        </div>
        <div style={{ display: "flex", gap: "0.4rem", alignItems: "center", flexWrap: "wrap" }}>
          <select className="zf-select" style={{ width: 155 }} value={runRepoId} onChange={(e) => setRunRepoId(e.target.value)}>
            <option value="">默认绑定仓库</option>
            {repositories.map((r) => (
              <option key={r.id} value={r.id}>{r.name}</option>
            ))}
          </select>
          <input className="zf-input" style={{ width: 105 }} value={runBaseBranch} onChange={(e) => setRunBaseBranch(e.target.value)} placeholder="基准分支 main" />
          <input className="zf-input" style={{ width: 120 }} value={runWorkBranch} onChange={(e) => setRunWorkBranch(e.target.value)} placeholder="工作分支(自动)" />
          <input className="zf-input" style={{ width: 155 }} value={inputsJson} onChange={(e) => setInputsJson(e.target.value)} placeholder='inputs JSON' />
          <button className="zf-btn zf-btn-primary" onClick={triggerRun}>{dict.triggerRun}</button>
        </div>
      </div>

      <div className="zf-card" style={{ display: "grid", gap: "0.45rem" }}>
        <strong style={{ fontSize: "0.82rem", color: "var(--accent-amber)" }}>沙盒环境策略 & 默认代码仓库</strong>
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(165px, 1fr))", gap: "0.45rem", alignItems: "center" }}>
          <select
            className="zf-select"
            value={currentSandbox.mode || "ephemeral"}
            onChange={(e) =>
              patchSandbox({
                mode: e.target.value as "ephemeral" | "persistent",
                sandbox_ref: e.target.value === "persistent" ? currentSandbox.sandbox_ref || "default" : currentSandbox.sandbox_ref || null,
              })
            }
          >
            <option value="ephemeral">{dict.sandboxEphemeral}</option>
            <option value="persistent">{dict.sandboxPersistent}</option>
          </select>
          <select className="zf-select" value={currentSandbox.driver || "auto"} onChange={(e) => patchSandbox({ driver: e.target.value })}>
            <option value="auto">driver: auto</option>
            <option value="docker">driver: docker</option>
            <option value="os_sandbox">os_sandbox</option>
            <option value="cow">cow</option>
            <option value="passthrough">passthrough</option>
          </select>
          <select className="zf-select" value={currentSandbox.sandbox_ref || ""} onChange={(e) => patchSandbox({ sandbox_ref: e.target.value || null })}>
            <option value="">{(currentSandbox.mode || "ephemeral") === "persistent" ? "default 常驻" : "无母版"}</option>
            {persistentSandboxes.map((s) => (
              <option key={s.id} value={s.key}>{s.name} ({s.key})</option>
            ))}
          </select>
          <input className="zf-input" value={currentSandbox.image || ""} onChange={(e) => patchSandbox({ image: e.target.value || null })} placeholder="镜像 zhuye-flow-sandbox:latest" />
          <input
            className="zf-input"
            value={(currentSandbox.allowed_domains || []).join(",")}
            onChange={(e) => patchSandbox({ allowed_domains: e.target.value.split(",").map((x) => x.trim()).filter(Boolean) })}
            placeholder="外网域名白名单"
          />
          <select
            className="zf-select"
            value={ir.metadata?.repository_ref || ""}
            onChange={(e) => setIr((prev) => ({ ...prev, metadata: { ...prev.metadata, repository_ref: e.target.value || null } }))}
          >
            <option value="">-- 默认仓库 --</option>
            {repositories.map((r) => (
              <option key={r.id} value={r.name}>{r.name}</option>
            ))}
          </select>
          <input
            className="zf-input"
            value={ir.metadata?.default_base_branch || ""}
            onChange={(e) => setIr((prev) => ({ ...prev, metadata: { ...prev.metadata, default_base_branch: e.target.value || null } }))}
            placeholder="默认分支 main"
          />
        </div>
      </div>

      {(statusMsg || (preflight && !preflight.ready)) && (
        <div className="zf-card" style={{ borderColor: preflight && !preflight.ready ? "var(--status-warning)" : "var(--accent-amber)", fontSize: "0.85rem" }}>
          {statusMsg && <div>{statusMsg}</div>}
          {preflight && preflight.issues.length > 0 && (
            <ul style={{ margin: "0.35rem 0 0", paddingLeft: "1.2rem", color: "var(--status-warning)" }}>
              {preflight.issues.map((i, idx) => (
                <li key={idx}>[{i.severity}] {i.message}</li>
              ))}
            </ul>
          )}
        </div>
      )}

      <div style={{ display: "grid", gridTemplateColumns: viewMode === "split" ? "1.35fr 1fr" : "1fr", gap: "0.85rem" }}>
        {viewMode !== "toml" && (
          <div style={{ display: "grid", gap: "0.75rem", minWidth: 0 }}>
            <FlowCanvas
              ir={ir}
              height={460}
              selectedNodeId={selectedNodeId}
              selectedEdgeId={selectedEdgeId}
              onSelectNode={setSelectedNodeId}
              onSelectEdge={setSelectedEdgeId}
              onConnectEdge={handleConnectEdge}
              onMoveNodes={handleMoveNodes}
            />
            <WorkflowInspectorDrawer
              selectedNode={selectedNode}
              selectedEdge={selectedEdge}
              isFinallySelected={isFinallySelected}
              roles={roles}
              harnesses={harnesses}
              allNodeIds={ir.nodes.map((n) => n.id)}
              onPatchNode={patchSelectedNode}
              onToggleFinally={toggleSelectedFinally}
              onDeleteNode={deleteSelectedNode}
              onPatchEdge={patchSelectedEdge}
              onDeleteEdge={deleteSelectedEdge}
            />
          </div>
        )}

        {viewMode !== "canvas" && (
          <div className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "start", minWidth: 0 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>TOML 定义源码</strong>
              <button className="zf-btn" onClick={validateFromToml}>从 TOML 刷新画布</button>
            </div>
            <textarea
              className="zf-textarea"
              style={{ fontFamily: "ui-monospace, SFMono-Regular, monospace", fontSize: "0.8rem", minHeight: 500 }}
              value={tomlSrc}
              onChange={(e) => setTomlSrc(e.target.value)}
            />
          </div>
        )}
      </div>
    </div>
  );
}
