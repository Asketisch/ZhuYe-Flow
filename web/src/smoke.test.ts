import { describe, expect, it } from "vitest";
import { getDict } from "./i18n/translations";
import {
  applySelectionToNodes,
  autoLayoutWorkflowIr,
  edgeConditionLabel,
  effectiveEdgesForIr,
  irToFlowGraph,
  reconcileFlowEdges,
  reconcileFlowNodes,
  syncPositionsToIr,
} from "./studio/graphCodec";
import type { WorkflowIr } from "./types/flow";

const SAMPLE_IR: WorkflowIr = {
  schema_version: "v1",
  key: "demo-test",
  name: "Demo",
  description: "",
  defaults: {},
  nodes: [
    {
      id: "plan",
      title: "Plan",
      kind: "agent",
      harness: "zhuye",
      policy: {},
    },
    {
      id: "gate",
      title: "Gate",
      kind: "approval",
      reject_to: "plan",
      policy: {},
    },
  ],
  edges: [],
  finally_nodes: [
    {
      id: "cleanup",
      title: "Cleanup",
      kind: "task",
      executor: "shell",
    },
  ],
};

describe("ZhuYe-Flow Web Studio codecs & i18n", () => {
  it("supports bilingual dictionaries", () => {
    expect(getDict("zh").brand).toBe("ZhuYe-Flow");
    expect(getDict("zh").navWorkbench).toBe("AI 工作台");
    expect(getDict("en").approve).toBe("Approve");
    expect(getDict("en").navWorkbench).toBe("AI Workbench");
  });

  it("derives sequential edges and reject_to loop edges in React Flow projection", () => {
    const derived = effectiveEdgesForIr(SAMPLE_IR);
    expect(derived).toHaveLength(1);
    expect(derived[0].source).toBe("plan");
    expect(derived[0].target).toBe("gate");

    const { nodes, edges } = irToFlowGraph(SAMPLE_IR, { plan: "succeeded" });
    expect(nodes).toHaveLength(3);
    expect(nodes[0].data.liveStatus).toBe("succeeded");
    expect(nodes[2].id).toBe("finally::cleanup");
    expect(edges.some((e) => e.label === "reject_to" && e.source === "gate" && e.target === "plan")).toBe(true);

    const moved = syncPositionsToIr(SAMPLE_IR, [
      { ...nodes[0], position: { x: 123, y: 456 } },
    ]);
    expect(moved.nodes[0].ui).toEqual({ x: 123, y: 456 });
  });

  it("formats declarative edge conditions cleanly", () => {
    expect(edgeConditionLabel({ type: "route_label", values: ["fast", "qa"] })).toBe("route: fast,qa");
    expect(edgeConditionLabel({ type: "on_failure" })).toBe("on_fail");
  });

  it("preserves unchanged node/edge references and dragged positions during reconciliation", () => {
    const initial = irToFlowGraph(SAMPLE_IR, {});
    const dragged = initial.nodes.map((n, i) =>
      i === 0 ? { ...n, position: { x: 420, y: 180 }, measured: { width: 200, height: 80 } } : n,
    );
    // 拖拽进行中或状态轮询刷新时保留原节点位置与未变引用
    const updatedGraph = irToFlowGraph(SAMPLE_IR, { plan: "running" });
    const reconciled = reconcileFlowNodes(dragged, updatedGraph.nodes, "plan", true);
    expect(reconciled[0].position).toEqual({ x: 420, y: 180 });
    expect(reconciled[0].data.liveStatus).toBe("running");
    expect(reconciled[0].selected).toBe(true);
    expect(reconciled[1]).toBe(dragged[1]);

    // 仅切换选中状态时，未涉及的节点保持引用完全一致
    const selectedOnly = applySelectionToNodes(reconciled, "gate");
    expect(selectedOnly[0].selected).toBe(false);
    expect(selectedOnly[1].selected).toBe(true);
    expect(selectedOnly[2]).toBe(reconciled[2]);

    // 边未变更时直接返回原数组引用
    const sameEdges = reconcileFlowEdges(initial.edges, irToFlowGraph(SAMPLE_IR, {}).edges);
    expect(sameEdges).toBe(initial.edges);

    // 自动排版应按 DAG 拓扑层序为所有节点分配新坐标
    const laidOut = autoLayoutWorkflowIr(SAMPLE_IR);
    expect(laidOut.nodes[0].ui).toBeTruthy();
    expect(laidOut.nodes[1].ui!.x).toBeGreaterThan(laidOut.nodes[0].ui!.x);
  });
});
