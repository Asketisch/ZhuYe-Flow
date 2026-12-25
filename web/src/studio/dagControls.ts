import type { EdgeSpec, RuntimeBreakpoints, WorkflowIr } from "../types/flow";
import { effectiveEdgesForIr } from "./graphCodec";

/** 计算某节点在当前 DAG 中的合法跳转目标（所有拓扑可达的前置祖先节点 ID + 节点自身） */
export function computePredecessorIds(
  ir: Pick<WorkflowIr, "nodes" | "edges">,
  nodeId: string,
  includeSelf = false,
): { predecessors: string[]; distanceMap: Record<string, number> } {
  const validIds = new Set(ir.nodes.map((n) => n.id));
  if (!validIds.has(nodeId)) {
    return { predecessors: [], distanceMap: {} };
  }

  // 构建双向拓扑邻接表（无显式 edges 时自动推导线性隐式边）
  const effectiveEdges = effectiveEdgesForIr(ir as WorkflowIr);
  const parents = new Map<string, string[]>();
  const adj = new Map<string, string[]>();
  for (const edge of effectiveEdges) {
    if (!validIds.has(edge.source) || !validIds.has(edge.target)) continue;
    const pList = parents.get(edge.target) ?? [];
    pList.push(edge.source);
    parents.set(edge.target, pList);

    const cList = adj.get(edge.source) ?? [];
    cList.push(edge.target);
    adj.set(edge.source, cList);
  }

  const distanceMap: Record<string, number> = {};
  if (includeSelf) {
    distanceMap[nodeId] = 0;
  }

  const queue: Array<{ id: string; dist: number }> = [{ id: nodeId, dist: 0 }];
  const visited = new Set<string>([nodeId]);
  while (queue.length > 0) {
    const cur = queue.shift()!;
    for (const prev of parents.get(cur.id) ?? []) {
      if (visited.has(prev)) continue;
      visited.add(prev);
      const nextDist = cur.dist + 1;
      distanceMap[prev] = nextDist;
      queue.push({ id: prev, dist: nextDist });
    }
  }

  const orderIndex = new Map<string, number>();
  ir.nodes.forEach((n, idx) => orderIndex.set(n.id, idx));

  const predecessors = Object.keys(distanceMap).sort((a, b) => {
    const da = distanceMap[a] ?? 0;
    const db = distanceMap[b] ?? 0;
    if (da !== db) return da - db;
    return (orderIndex.get(a) ?? 0) - (orderIndex.get(b) ?? 0);
  });

  return { predecessors, distanceMap };
}

/** 根据目标前置节点与现有 Edges 计算跳转后会被重置并重跑的下游节点集合 */
export function computeResetSubgraphIds(
  edges: EdgeSpec[],
  allNodeIds: string[],
  targetNodeId: string,
): string[] {
  const valid = new Set(allNodeIds);
  if (!valid.has(targetNodeId)) return [];
  const adj = new Map<string, string[]>();
  for (const edge of edges) {
    if (!valid.has(edge.source) || !valid.has(edge.target)) continue;
    const arr = adj.get(edge.source) ?? [];
    arr.push(edge.target);
    adj.set(edge.source, arr);
  }
  const visited = new Set<string>([targetNodeId]);
  const queue = [targetNodeId];
  while (queue.length > 0) {
    const cur = queue.shift()!;
    for (const next of adj.get(cur) ?? []) {
      if (!visited.has(next)) {
        visited.add(next);
        queue.push(next);
      }
    }
  }
  return allNodeIds.filter((id) => visited.has(id));
}

/** 规范化运行时动态断点结构 */
export function buildRuntimeBreakpoints(
  before: Iterable<string>,
  after: Iterable<string>,
): RuntimeBreakpoints {
  return {
    before: Array.from(new Set(before)).sort(),
    after: Array.from(new Set(after)).sort(),
  };
}

/** 切换某节点在指定阶段（before / after）的动态断点 */
export function toggleRuntimeBreakpoint(
  current: RuntimeBreakpoints | undefined,
  phase: "before" | "after",
  nodeId: string,
): RuntimeBreakpoints {
  const before = new Set(current?.before ?? []);
  const after = new Set(current?.after ?? []);
  const target = phase === "before" ? before : after;
  if (target.has(nodeId)) {
    target.delete(nodeId);
  } else {
    target.add(nodeId);
  }
  return buildRuntimeBreakpoints(before, after);
}
