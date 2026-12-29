import {
  createContext,
  memo,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import {
  applyEdgeChanges,
  applyNodeChanges,
  Background,
  Controls,
  Handle,
  MiniMap,
  Position,
  ReactFlow,
  type Connection,
  type Edge,
  type FitViewOptions,
  type Node,
  type NodeProps,
  type OnEdgesChange,
  type OnNodesChange,
  type ReactFlowInstance,
} from "@xyflow/react";
import {
  applySelectionToNodes,
  irToFlowGraph,
  reconcileFlowEdges,
  reconcileFlowNodes,
  type FlowNodeData,
} from "../studio/graphCodec";
import type { RuntimeBreakpoints, WorkflowIr } from "../types/flow";

const RuntimeBreakpointsContext = createContext<RuntimeBreakpoints | undefined>(undefined);

const STATUS_BORDER: Record<string, string> = {
  succeeded: "var(--status-success)",
  running: "var(--status-running)",
  waiting_approval: "var(--status-warning)",
  waiting_input: "var(--status-warning)",
  paused: "var(--status-warning)",
  failed: "var(--status-danger)",
  skipped: "var(--status-muted)",
  reworked: "var(--accent-amber)",
};

const HANDLE_STYLE: CSSProperties = { background: "var(--accent-amber)", width: 9, height: 9 };
const MINIMAP_STYLE: CSSProperties = {
  background: "var(--bg-surface)",
  border: "1px solid var(--border-subtle)",
};
const FIT_VIEW_OPTIONS: FitViewOptions<Node<FlowNodeData>> = { padding: 0.2 };
const PRO_OPTIONS = { hideAttribution: true };

const FlowNodeCard = memo(function FlowNodeCard({
  data,
  selected,
}: NodeProps<Node<FlowNodeData>>) {
  const { spec, isFinally, liveStatus } = data;
  const breakpoints = useContext(RuntimeBreakpointsContext);
  const hasPauseBefore =
    Boolean(spec.interaction?.pause_before) || Boolean(breakpoints?.before?.includes(spec.id));
  const hasPauseAfter =
    Boolean(spec.interaction?.pause_after) || Boolean(breakpoints?.after?.includes(spec.id));
  const hasInputSchema =
    Boolean(spec.interaction?.before_input) || Boolean(spec.interaction?.after_input);
  const borderColor =
    (liveStatus && STATUS_BORDER[liveStatus]) ||
    (selected ? "var(--accent-amber)" : "var(--border-strong)");

  const kindLabel =
    spec.kind === "task"
      ? `Task · ${spec.executor || "shell"}`
      : spec.kind === "agent"
        ? `Agent · ${spec.role_ref || spec.harness || "zhuye"}`
        : spec.kind === "approval"
          ? "Approval"
          : spec.kind === "sub_flow"
            ? `SubFlow · ${spec.workflow_ref || ""}`
            : spec.kind === "discussion"
              ? `Council · ${spec.max_rounds || 3}r`
              : "Join";

  const artifactsCount = spec.artifact_outputs?.length ?? 0;
  const gateCount = spec.verification?.length ?? 0;
  const hasLoop = Boolean(spec.self_loop?.enabled);
  const rejectTarget = spec.reject_to || spec.policy?.reject_to;

  return (
    <div
      style={{
        minWidth: 215,
        maxWidth: 265,
        padding: "0.65rem 0.85rem",
        borderRadius: "var(--radius-md)",
        background: isFinally ? "var(--bg-elevated)" : "var(--bg-surface)",
        border: `2px ${spec.enabled === false ? "dashed" : "solid"} ${borderColor}`,
        opacity: spec.enabled === false ? 0.68 : 1,
        boxShadow: selected
          ? "0 0 0 3px var(--accent-soft)"
          : liveStatus === "running"
            ? "0 0 0 2px var(--accent-soft)"
            : "var(--shadow-card)",
        color: "var(--text-primary)",
        fontSize: "0.82rem",
        contain: "layout style",
      }}
    >
      <Handle type="target" position={Position.Left} style={HANDLE_STYLE} />
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
        <span style={{ fontSize: "0.69rem", color: "var(--accent-amber)", fontWeight: 700 }}>
          {isFinally ? `FINALLY · ${kindLabel}` : kindLabel}
        </span>
        {liveStatus && (
          <span
            className="zf-badge"
            style={{
              borderColor,
              color: borderColor,
              fontSize: "0.65rem",
              padding: "0.06rem 0.4rem",
            }}
          >
            {liveStatus}
          </span>
        )}
      </div>
      <div style={{ fontWeight: 600, marginTop: 4, lineHeight: 1.3 }}>{spec.title || spec.id}</div>
      <div style={{ fontSize: "0.7rem", color: "var(--text-muted)", marginTop: 3, display: "flex", flexWrap: "wrap", gap: 4 }}>
        <span>#{spec.id}</span>
        {spec.model && <span>· {spec.model}</span>}
        {spec.enabled === false && <span>· disabled</span>}
        {spec.skip_condition && <span>· if</span>}
      </div>
      {(artifactsCount > 0 ||
        gateCount > 0 ||
        hasLoop ||
        rejectTarget ||
        hasPauseBefore ||
        hasPauseAfter ||
        hasInputSchema) && (
        <div style={{ display: "flex", gap: 4, flexWrap: "wrap", marginTop: 6 }}>
          {hasPauseBefore && (
            <span
              className="zf-badge"
              style={{ fontSize: "0.64rem", padding: "0 0.35rem", color: "var(--status-warning)" }}
            >
              ⏸ 前停
            </span>
          )}
          {hasPauseAfter && (
            <span
              className="zf-badge"
              style={{ fontSize: "0.64rem", padding: "0 0.35rem", color: "var(--status-warning)" }}
            >
              ⏸ 后停
            </span>
          )}
          {hasInputSchema && (
            <span
              className="zf-badge"
              style={{ fontSize: "0.64rem", padding: "0 0.35rem", color: "var(--accent-amber)" }}
            >
              ✎ 输入
            </span>
          )}
          {gateCount > 0 && (
            <span className="zf-badge" style={{ fontSize: "0.64rem", padding: "0 0.35rem" }}>
              gate×{gateCount}
            </span>
          )}
          {artifactsCount > 0 && (
            <span className="zf-badge" style={{ fontSize: "0.64rem", padding: "0 0.35rem" }}>
              out×{artifactsCount}
            </span>
          )}
          {hasLoop && (
            <span className="zf-badge" style={{ fontSize: "0.64rem", padding: "0 0.35rem", color: "var(--accent-amber)" }}>
              loop×{spec.self_loop?.max_iterations}
            </span>
          )}
          {rejectTarget && (
            <span className="zf-badge" style={{ fontSize: "0.64rem", padding: "0 0.35rem", color: "var(--status-danger)" }}>
              ↩ {rejectTarget}
            </span>
          )}
        </div>
      )}
      <Handle type="source" position={Position.Right} style={HANDLE_STYLE} />
    </div>
  );
});

const nodeTypes = { flowNode: FlowNodeCard };

interface Props {
  ir: WorkflowIr;
  liveStatuses?: Record<string, string>;
  breakpoints?: RuntimeBreakpoints;
  height?: string | number;
  selectedNodeId?: string | null;
  selectedEdgeId?: string | null;
  onSelectNode?: (nodeId: string | null) => void;
  onSelectEdge?: (edgeId: string | null) => void;
  onConnectEdge?: (conn: Connection) => void;
  onMoveNodes?: (nodes: Node<FlowNodeData>[]) => void;
}

const EMPTY_STATUSES: Record<string, string> = {};

export function FlowCanvas({
  ir,
  liveStatuses = EMPTY_STATUSES,
  breakpoints,
  height = 460,
  selectedNodeId,
  selectedEdgeId,
  onSelectNode,
  onSelectEdge,
  onConnectEdge,
  onMoveNodes,
}: Props) {
  const [nodes, setNodes] = useState<Node<FlowNodeData>[]>(() => {
    const g = irToFlowGraph(ir, liveStatuses);
    return applySelectionToNodes(g.nodes, selectedNodeId);
  });
  const [edges, setEdges] = useState<Edge[]>(() => irToFlowGraph(ir, liveStatuses).edges);
  const [showMinimap, setShowMinimap] = useState(true);

  const isDraggingRef = useRef(false);
  const selectedRef = useRef<string | null | undefined>(selectedNodeId);
  selectedRef.current = selectedNodeId;
  const lastWorkflowKeyRef = useRef<string>(ir.key);
  const rfInstanceRef = useRef<ReactFlowInstance<Node<FlowNodeData>, Edge> | null>(null);

  useEffect(() => {
    const workflowSwitched = lastWorkflowKeyRef.current !== ir.key;
    lastWorkflowKeyRef.current = ir.key;

    const g = irToFlowGraph(ir, liveStatuses);
    if (workflowSwitched) {
      setNodes(applySelectionToNodes(g.nodes, selectedRef.current));
      setEdges(g.edges);
      requestAnimationFrame(() => {
        void rfInstanceRef.current?.fitView(FIT_VIEW_OPTIONS);
      });
      return;
    }

    setNodes((prev) =>
      reconcileFlowNodes(prev, g.nodes, selectedRef.current, isDraggingRef.current),
    );
    setEdges((prev) =>
      reconcileFlowEdges(
        prev,
        g.edges.map((e) =>
          e.id === selectedEdgeId
            ? { ...e, selected: true, style: { ...e.style, strokeWidth: 3 } }
            : e,
        ),
      ),
    );
  }, [ir, liveStatuses, selectedEdgeId]);

  useEffect(() => {
    setNodes((prev) => applySelectionToNodes(prev, selectedNodeId));
  }, [selectedNodeId]);

  const handleNodesChange = useCallback<OnNodesChange<Node<FlowNodeData>>>((changes) => {
    setNodes((nds) => applyNodeChanges(changes, nds));
  }, []);

  const handleEdgesChange = useCallback<OnEdgesChange<Edge>>((changes) => {
    setEdges((eds) => applyEdgeChanges(changes, eds));
  }, []);

  const handleNodeDragStart = useCallback(() => {
    isDraggingRef.current = true;
  }, []);

  const handleNodeDragStop = useCallback(
    (_event: unknown, _node: Node<FlowNodeData>, allNodes: Node<FlowNodeData>[]) => {
      isDraggingRef.current = false;
      onMoveNodes?.(allNodes);
    },
    [onMoveNodes],
  );

  const handleNodeClick = useCallback(
    (_event: unknown, node: Node<FlowNodeData>) => {
      onSelectEdge?.(null);
      onSelectNode?.(node.id);
    },
    [onSelectNode, onSelectEdge],
  );

  const handleEdgeClick = useCallback(
    (_event: unknown, edge: Edge) => {
      if (edge.id.startsWith("rework_")) return;
      onSelectNode?.(null);
      onSelectEdge?.(edge.id);
    },
    [onSelectNode, onSelectEdge],
  );

  const handlePaneClick = useCallback(() => {
    onSelectNode?.(null);
    onSelectEdge?.(null);
  }, [onSelectNode, onSelectEdge]);

  const handleConnect = useCallback(
    (conn: Connection) => {
      onConnectEdge?.(conn);
    },
    [onConnectEdge],
  );

  const handleInit = useCallback((instance: ReactFlowInstance<Node<FlowNodeData>, Edge>) => {
    rfInstanceRef.current = instance;
  }, []);

  return (
    <div
      style={{
        position: "relative",
        height,
        width: "100%",
        background: "var(--bg-canvas)",
        border: "1px solid var(--border-subtle)",
        borderRadius: "var(--radius-lg)",
        overflow: "hidden",
      }}
    >
      <div
        style={{
          position: "absolute",
          top: 10,
          right: 10,
          zIndex: 5,
          display: "flex",
          gap: 6,
          alignItems: "center",
        }}
      >
        <button
          className="zf-btn"
          style={{ padding: "0.22rem 0.55rem", fontSize: "0.74rem" }}
          onClick={() => void rfInstanceRef.current?.fitView(FIT_VIEW_OPTIONS)}
        >
          Fit
        </button>
        <button
          className="zf-btn"
          style={{ padding: "0.22rem 0.55rem", fontSize: "0.74rem" }}
          onClick={() => setShowMinimap((m) => !m)}
        >
          {showMinimap ? "Hide Map" : "Map"}
        </button>
      </div>
      <RuntimeBreakpointsContext.Provider value={breakpoints}>
        <ReactFlow
          nodes={nodes}
          edges={edges}
          nodeTypes={nodeTypes}
          fitView
          fitViewOptions={FIT_VIEW_OPTIONS}
          minZoom={0.2}
          maxZoom={2}
          proOptions={PRO_OPTIONS}
          onInit={handleInit}
          onNodesChange={handleNodesChange}
          onEdgesChange={handleEdgesChange}
          onNodeClick={handleNodeClick}
          onEdgeClick={handleEdgeClick}
          onPaneClick={handlePaneClick}
          onConnect={handleConnect}
          onNodeDragStart={handleNodeDragStart}
          onNodeDragStop={handleNodeDragStop}
        >
          <Background color="var(--border-subtle)" gap={18} />
          <Controls />
          {showMinimap && (
            <MiniMap style={MINIMAP_STYLE} nodeColor="var(--text-secondary)" pannable zoomable />
          )}
        </ReactFlow>
      </RuntimeBreakpointsContext.Provider>
    </div>
  );
}

export type { Edge };
