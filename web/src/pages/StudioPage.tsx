import { useEffect, useState } from "react";
import type { Connection, Node } from "@xyflow/react";
import { flowApi } from "../api/client";
import { FlowCanvas } from "../components/FlowCanvas";
import type { I18nDict } from "../i18n/translations";
import { syncPositionsToIr, type FlowNodeData } from "../studio/graphCodec";
import type {
  AgentRoleRow,
  HarnessDescriptor,
  NodeSpec,
  PreflightReport,
  WorkflowIr,
  WorkflowRecord,
} from "../types/flow";

const STARTER_IR: WorkflowIr = {
  schema_version: "v1",
  key: "custom-sop",
  name: "自定义 Task × Agent 工作流",
  description: "支持可视化画布与 TOML 双向同步",
  defaults: { branch: "main" },
  sandbox: { driver: "os_sandbox" },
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
  onRefresh: () => void;
  onRunStarted: (runId: string) => void;
}

export function StudioPage({
  dict,
  activeProjectId,
  workflows,
  roles,
  harnesses,
  onRefresh,
  onRunStarted,
}: Props) {
  const [viewMode, setViewMode] = useState<"split" | "canvas" | "toml">("split");
  const [selectedWfId, setSelectedWfId] = useState<string>("");
  const [ir, setIr] = useState<WorkflowIr>(STARTER_IR);
  const [tomlSrc, setTomlSrc] = useState<string>("");
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [preflight, setPreflight] = useState<PreflightReport | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [inputsJson, setInputsJson] = useState<string>("{}");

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
    setPreflight(null);
    setStatusMsg(null);
  }

  async function validateFromCanvas(nextIr: WorkflowIr) {
    try {
      const res = await flowApi.validateWorkflow({ project_id: activeProjectId, ir: nextIr });
      setTomlSrc(res.canonical_toml);
      setIr(res.resolved_ir);
      setPreflight(res.preflight);
      setStatusMsg("画布与 TOML 已同步校验通过");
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
      setIr(res.resolved_ir);
      setPreflight(res.preflight);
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
      setStatusMsg(publish ? `已发布修订 v${saved.current_revision}` : `已保存草稿 v${saved.current_revision}`);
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
      const run = await flowApi.triggerRun(selectedWfId, parsedInputs);
      onRunStarted(run.id);
    } catch (e) {
      setStatusMsg(e instanceof Error ? e.message : String(e));
    }
  }

  function addNode(kind: NodeSpec["kind"], executor?: string) {
    const id = `${kind}_${ir.nodes.length + 1}`;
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
    void validateFromCanvas(next);
  }

  function handleConnectEdge(conn: Connection) {
    if (!conn.source || !conn.target) return;
    const next = {
      ...ir,
      edges: [
        ...ir.edges,
        {
          id: `e_${conn.source}_${conn.target}_${ir.edges.length}`,
          source: conn.source,
          target: conn.target,
          condition: { type: "on_success" as const },
        },
      ],
    };
    setIr(next);
    void validateFromCanvas(next);
  }

  function handleMoveNodes(rfNodes: Node<FlowNodeData>[]) {
    const updated = syncPositionsToIr(ir, rfNodes);
    setIr(updated);
  }

  const selectedNode = ir.nodes.find((n) => n.id === selectedNodeId) || null;

  function patchSelectedNode(patch: Partial<NodeSpec>) {
    if (!selectedNode) return;
    const next: WorkflowIr = {
      ...ir,
      nodes: ir.nodes.map((n) => (n.id === selectedNode.id ? { ...n, ...patch } : n)),
    };
    setIr(next);
  }

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
          <select
            className="zf-select"
            style={{ width: 240 }}
            value={selectedWfId}
            onChange={(e) => {
              const found = workflows.find((w) => w.id === e.target.value);
              if (found) selectWorkflow(found);
            }}
          >
            <option value="">-- 新建空白工作流 --</option>
            {workflows.map((w) => (
              <option key={w.id} value={w.id}>
                {w.is_blueprint ? "[蓝图] " : ""}
                {w.name} ({w.key})
              </option>
            ))}
          </select>
          <button className="zf-btn" onClick={() => setViewMode("split")}>{dict.splitTab}</button>
          <button className="zf-btn" onClick={() => setViewMode("canvas")}>{dict.canvasTab}</button>
          <button className="zf-btn" onClick={() => setViewMode("toml")}>{dict.tomlTab}</button>
        </div>

        <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
          <button className="zf-btn" onClick={() => (viewMode === "toml" ? validateFromToml() : validateFromCanvas(ir))}>
            {dict.validate}
          </button>
          <button className="zf-btn" onClick={() => saveWorkflow(false)}>{dict.saveDraft}</button>
          <button className="zf-btn zf-btn-primary" onClick={() => saveWorkflow(true)}>{dict.publish}</button>
        </div>
      </div>

      <div className="zf-card" style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
          <button className="zf-btn" onClick={() => addNode("task", "shell")}>+ Shell 节点</button>
          <button className="zf-btn" onClick={() => addNode("task", "http")}>+ HTTP 节点</button>
          <button className="zf-btn" onClick={() => addNode("agent")}>+ Agent 节点</button>
          <button className="zf-btn" onClick={() => addNode("approval")}>+ 审批关口</button>
          <button className="zf-btn" onClick={() => addNode("join")}>+ Join 汇合</button>
        </div>
        <div style={{ display: "flex", gap: "0.45rem", alignItems: "center" }}>
          <input
            className="zf-input"
            style={{ width: 190 }}
            value={inputsJson}
            onChange={(e) => setInputsJson(e.target.value)}
            placeholder='Run inputs JSON e.g. {"env":"dev"}'
          />
          <button className="zf-btn zf-btn-primary" onClick={triggerRun}>
            {dict.triggerRun}
          </button>
        </div>
      </div>

      {(statusMsg || (preflight && !preflight.ready)) && (
        <div className="zf-card" style={{ borderColor: preflight && !preflight.ready ? "var(--status-warning)" : "var(--accent-amber)", fontSize: "0.85rem" }}>
          {statusMsg && <div>{statusMsg}</div>}
          {preflight && preflight.issues.length > 0 && (
            <ul style={{ margin: "0.35rem 0 0", paddingLeft: "1.2rem", color: "var(--status-warning)" }}>
              {preflight.issues.map((i, idx) => (
                <li key={idx}>{i.message}</li>
              ))}
            </ul>
          )}
        </div>
      )}

      <div
        style={{
          display: "grid",
          gridTemplateColumns: viewMode === "split" ? "1.35fr 1fr" : "1fr",
          gap: "0.85rem",
        }}
      >
        {viewMode !== "toml" && (
          <div style={{ display: "grid", gap: "0.75rem" }}>
            <FlowCanvas
              ir={ir}
              height={480}
              selectedNodeId={selectedNodeId}
              onSelectNode={setSelectedNodeId}
              onConnectEdge={handleConnectEdge}
              onMoveNodes={handleMoveNodes}
            />
            {selectedNode && (
              <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
                <strong>节点属性检查器 · #{selectedNode.id}</strong>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" }}>
                  <input
                    className="zf-input"
                    value={selectedNode.title}
                    onChange={(e) => patchSelectedNode({ title: e.target.value })}
                    placeholder="节点标题"
                  />
                  <input
                    className="zf-input"
                    value={selectedNode.reject_to || selectedNode.policy?.reject_to || ""}
                    onChange={(e) =>
                      patchSelectedNode({
                        reject_to: e.target.value || null,
                        policy: { ...selectedNode.policy, reject_to: e.target.value || null },
                      })
                    }
                    placeholder="驳回返工目标节点 ID (reject_to)"
                  />
                </div>
                {selectedNode.kind === "agent" && (
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: "0.5rem" }}>
                    <select
                      className="zf-select"
                      value={selectedNode.role_ref || ""}
                      onChange={(e) => patchSelectedNode({ role_ref: e.target.value || null })}
                    >
                      <option value="">-- 无绑定 Role --</option>
                      {roles.map((r) => (
                        <option key={r.id} value={r.key}>{r.name} ({r.key})</option>
                      ))}
                    </select>
                    <select
                      className="zf-select"
                      value={selectedNode.harness || "zhuye"}
                      onChange={(e) => patchSelectedNode({ harness: e.target.value })}
                    >
                      {harnesses.map((h) => (
                        <option key={h.id} value={h.id}>{h.display_name}</option>
                      ))}
                    </select>
                    <input
                      className="zf-input"
                      value={selectedNode.model || ""}
                      onChange={(e) => patchSelectedNode({ model: e.target.value || null })}
                      placeholder="模型覆盖 (如 mock / claude...)"
                    />
                  </div>
                )}
                {selectedNode.kind === "agent" && (
                  <textarea
                    className="zf-textarea"
                    rows={3}
                    value={selectedNode.node_prompt || ""}
                    onChange={(e) => patchSelectedNode({ node_prompt: e.target.value })}
                    placeholder="节点提示词（支持 Jinja 变量 {{ var }}）"
                  />
                )}
                {selectedNode.kind === "task" && selectedNode.executor === "shell" && (
                  <input
                    className="zf-input"
                    value={String(selectedNode.config?.command || "")}
                    onChange={(e) =>
                      patchSelectedNode({ config: { ...selectedNode.config, command: e.target.value } })
                    }
                    placeholder="Shell 命令"
                  />
                )}
                {selectedNode.kind === "approval" && (
                  <textarea
                    className="zf-textarea"
                    rows={2}
                    value={selectedNode.prompt || ""}
                    onChange={(e) => patchSelectedNode({ prompt: e.target.value })}
                    placeholder="人工确认提示词"
                  />
                )}
              </div>
            )}
          </div>
        )}

        {viewMode !== "canvas" && (
          <div className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "start" }}>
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
