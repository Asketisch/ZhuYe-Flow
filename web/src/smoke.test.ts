import { describe, expect, it } from "vitest";
import { getDict } from "./i18n/translations";
import {
  edgeConditionLabel,
  effectiveEdgesForIr,
  irToFlowGraph,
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
    expect(getDict("en").approve).toBe("Approve");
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
});
