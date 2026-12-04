import { useMemo } from "react";
import {
  Background,
  Controls,
  Handle,
  MiniMap,
  Position,
  ReactFlow,
  type Connection,
  type Edge,
  type Node,
  type NodeProps,
} from "@xyflow/react";
import { irToFlowGraph, type FlowNodeData } from "../studio/graphCodec";
import type { WorkflowIr } from "../types/flow";

const STATUS_BORDER: Record<string, string> = {
  succeeded: "var(--status-success)",
  running: "var(--status-running)",
  waiting_approval: "var(--status-warning)",
  failed: "var(--status-danger)",
  skipped: "var(--status-muted)",
  reworked: "var(--accent-amber)",
};

function FlowNodeCard({ data, selected }: NodeProps<Node<FlowNodeData>>) {
  const { spec, isFinally, liveStatus } = data;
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
            : "Join";

  return (
    <div
      style={{
        minWidth: 195,
        padding: "0.65rem 0.85rem",
        borderRadius: "var(--radius-md)",
        background: isFinally ? "var(--bg-elevated)" : "var(--bg-surface)",
        border: `2px ${spec.enabled === false ? "dashed" : "solid"} ${borderColor}`,
        boxShadow: selected ? "0 0 0 3px var(--accent-amber-soft)" : "var(--shadow-card)",
        color: "var(--text-primary)",
        fontSize: "0.82rem",
      }}
    >
      <Handle type="target" position={Position.Left} style={{ background: "var(--accent-amber)" }} />
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
        <span style={{ fontSize: "0.7rem", color: "var(--accent-amber)", fontWeight: 700 }}>
          {isFinally ? `FINALLY · ${kindLabel}` : kindLabel}
        </span>
        {liveStatus && (
          <span
            className="zf-badge"
            style={{
              borderColor,
              color: borderColor,
              fontSize: "0.66rem",
              padding: "0.08rem 0.4rem",
            }}
          >
            {liveStatus}
          </span>
        )}
      </div>
      <div style={{ fontWeight: 600, marginTop: 4 }}>{spec.title || spec.id}</div>
      <div style={{ fontSize: "0.72rem", color: "var(--text-muted)", marginTop: 2 }}>
        #{spec.id}
        {spec.skip_condition ? " · conditional" : ""}
      </div>
      <Handle type="source" position={Position.Right} style={{ background: "var(--accent-amber)" }} />
    </div>
  );
}

const nodeTypes = { flowNode: FlowNodeCard };

interface Props {
  ir: WorkflowIr;
  liveStatuses?: Record<string, string>;
  height?: string | number;
  selectedNodeId?: string | null;
  onSelectNode?: (nodeId: string | null) => void;
  onConnectEdge?: (conn: Connection) => void;
  onMoveNodes?: (nodes: Node<FlowNodeData>[]) => void;
}

export function FlowCanvas({
  ir,
  liveStatuses = {},
  height = 460,
  selectedNodeId,
  onSelectNode,
  onConnectEdge,
  onMoveNodes,
}: Props) {
  const { nodes, edges } = useMemo(() => {
    const g = irToFlowGraph(ir, liveStatuses);
    return {
      nodes: g.nodes.map((n) => ({ ...n, selected: n.id === selectedNodeId })),
      edges: g.edges,
    };
  }, [ir, liveStatuses, selectedNodeId]);

  return (
    <div
      style={{
        height,
        width: "100%",
        background: "var(--bg-canvas)",
        border: "1px solid var(--border-subtle)",
        borderRadius: "var(--radius-lg)",
        overflow: "hidden",
      }}
    >
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        onNodeClick={(_, n) => onSelectNode?.(n.id)}
        onPaneClick={() => onSelectNode?.(null)}
        onConnect={(c) => onConnectEdge?.(c)}
        onNodeDragStop={(_, __, all) => onMoveNodes?.(all)}
      >
        <Background color="var(--border-subtle)" gap={18} />
        <Controls />
        <MiniMap
          style={{ background: "var(--bg-surface)", border: "1px solid var(--border-subtle)" }}
          nodeColor="var(--accent-amber)"
        />
      </ReactFlow>
    </div>
  );
}

export type { Edge };
