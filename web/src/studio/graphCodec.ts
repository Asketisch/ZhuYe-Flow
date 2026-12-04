import { MarkerType, type Edge, type Node } from "@xyflow/react";
import type { EdgeCondition, EdgeSpec, NodeSpec, WorkflowIr } from "../types/flow";

export interface FlowNodeData extends Record<string, unknown> {
  spec: NodeSpec;
  isFinally: boolean;
  liveStatus?: string;
}

export function effectiveEdgesForIr(ir: WorkflowIr): EdgeSpec[] {
  if (ir.edges.length > 0 || ir.nodes.length <= 1) {
    return ir.edges;
  }
  const derived: EdgeSpec[] = [];
  for (let i = 0; i < ir.nodes.length - 1; i++) {
    derived.push({
      id: `auto_${i}`,
      source: ir.nodes[i].id,
      target: ir.nodes[i + 1].id,
      condition: { type: "on_success" },
    });
  }
  return derived;
}

export function edgeConditionLabel(cond: EdgeCondition): string {
  switch (cond.type) {
    case "always":
      return "always";
    case "on_success":
      return "ok";
    case "on_failure":
      return "on_fail";
    case "route_label":
      return `route: ${cond.values.join(",")}`;
    case "artifact_pointer":
      return `${cond.artifact}:${cond.pointer}`;
    case "default":
      return "default";
  }
}

export function irToFlowGraph(
  ir: WorkflowIr,
  liveStatuses: Record<string, string> = {},
): { nodes: Node<FlowNodeData>[]; edges: Edge[] } {
  const edges = effectiveEdgesForIr(ir);
  const layers: Record<string, number> = {};
  for (const n of ir.nodes) layers[n.id] = 0;
  for (let pass = 0; pass < ir.nodes.length; pass++) {
    for (const e of edges) {
      const srcL = layers[e.source] ?? 0;
      if ((layers[e.target] ?? 0) <= srcL) {
        layers[e.target] = srcL + 1;
      }
    }
  }

  const colBuckets: Record<number, number> = {};
  const rfNodes: Node<FlowNodeData>[] = ir.nodes.map((spec) => {
    const col = layers[spec.id] ?? 0;
    const rowIdx = colBuckets[col] ?? 0;
    colBuckets[col] = rowIdx + 1;
    const pos = spec.ui ? { x: spec.ui.x, y: spec.ui.y } : { x: col * 260 + 40, y: rowIdx * 135 + 40 };
    return {
      id: spec.id,
      type: "flowNode",
      position: pos,
      data: {
        spec,
        isFinally: false,
        liveStatus: liveStatuses[spec.id],
      },
    };
  });

  const maxCol = Math.max(0, ...Object.values(layers));
  ir.finally_nodes.forEach((spec, idx) => {
    const pos = spec.ui
      ? { x: spec.ui.x, y: spec.ui.y }
      : { x: (maxCol + 1) * 260 + 40, y: idx * 135 + 40 };
    rfNodes.push({
      id: `finally::${spec.id}`,
      type: "flowNode",
      position: pos,
      data: {
        spec,
        isFinally: true,
        liveStatus: liveStatuses[spec.id],
      },
    });
  });

  const rfEdges: Edge[] = edges.map((e, i) => {
    const color =
      e.condition.type === "on_failure"
        ? "var(--status-danger)"
        : e.condition.type === "route_label"
          ? "var(--accent-amber)"
          : "var(--border-strong)";
    return {
      id: e.id || `edge_${i}`,
      source: e.source,
      target: e.target,
      label: edgeConditionLabel(e.condition),
      type: "smoothstep",
      animated: liveStatuses[e.source] === "running",
      style: { stroke: color, strokeWidth: 2 },
      markerEnd: { type: MarkerType.ArrowClosed, color },
      data: { condition: e.condition },
    };
  });

  // 为配置了 reject_to 的节点追加虚线返工回环可视化边
  for (const n of ir.nodes) {
    const target = n.reject_to || n.policy?.reject_to;
    if (target) {
      rfEdges.push({
        id: `rework_${n.id}_${target}`,
        source: n.id,
        target,
        label: "reject_to",
        type: "smoothstep",
        style: { stroke: "var(--status-warning)", strokeDasharray: "5 4", strokeWidth: 1.6 },
        markerEnd: { type: MarkerType.ArrowClosed, color: "var(--status-warning)" },
      });
    }
  }

  return { nodes: rfNodes, edges: rfEdges };
}

export function syncPositionsToIr(ir: WorkflowIr, rfNodes: Node<FlowNodeData>[]): WorkflowIr {
  const posMap = new Map<string, { x: number; y: number }>();
  for (const n of rfNodes) {
    posMap.set(n.id, { x: Math.round(n.position.x), y: Math.round(n.position.y) });
  }
  return {
    ...ir,
    nodes: ir.nodes.map((n) => ({
      ...n,
      ui: posMap.get(n.id) ?? n.ui ?? null,
    })),
    finally_nodes: ir.finally_nodes.map((n) => ({
      ...n,
      ui: posMap.get(`finally::${n.id}`) ?? n.ui ?? null,
    })),
  };
}
