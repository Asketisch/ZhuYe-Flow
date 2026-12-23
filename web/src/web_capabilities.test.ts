import { describe, expect, it } from "vitest";
import { buildSimpleLineDiff, parseUnifiedDiff } from "./components/ui/DiffViewer";
import { getDictionariesForTest } from "./i18n/translations";
import {
  buildRuntimeBreakpoints,
  computePredecessorIds,
  computeResetSubgraphIds,
  toggleRuntimeBreakpoint,
} from "./studio/dagControls";
import { irToFlowGraph } from "./studio/graphCodec";
import type { WorkflowIr } from "./types/flow";
import { formatHashRoute, parseHashRoute } from "./utils/hashRoute";

describe("ZhuYe-Flow Web UI Primitives & Hash Routing", () => {
  it("enforces complete bilingual key parity across zh and en", () => {
    const dicts = getDictionariesForTest();
    const zhKeys = Object.keys(dicts.zh).sort();
    const enKeys = Object.keys(dicts.en).sort();
    expect(zhKeys).toEqual(enKeys);
    for (const k of zhKeys) {
      expect(dicts.zh[k as keyof typeof dicts.zh].trim().length).toBeGreaterThan(0);
      expect(dicts.en[k as keyof typeof dicts.en].trim().length).toBeGreaterThan(0);
    }
  });

  it("parses and formats URL hash routes accurately", () => {
    expect(parseHashRoute("#/runs/run_123")).toEqual({ tab: "runs", resourceId: "run_123" });
    expect(parseHashRoute("#/sandboxes/sbx_456")).toEqual({ tab: "sandboxes", resourceId: "sbx_456" });
    expect(parseHashRoute("#/projects")).toEqual({ tab: "projects", resourceId: null });
    expect(parseHashRoute("#/unknown-tab")).toBeNull();
    expect(formatHashRoute("studio", "wf-1")).toBe("#/studio/wf-1");
    expect(formatHashRoute("sandboxes", "sbx-1")).toBe("#/sandboxes/sbx-1");
    expect(formatHashRoute("workbench")).toBe("#/workbench");
  });

  it("parses unified git diffs and computes simple line diffs", () => {
    const diff = buildSimpleLineDiff("line1\nline2", "line1\nline2_updated\nline3", "src/app.ts");
    const files = parseUnifiedDiff(diff);
    expect(files).toHaveLength(1);
    expect(files[0].path).toBe("src/app.ts");
    expect(files[0].additions).toBe(2);
    expect(files[0].deletions).toBe(1);
  });

  it("computes topological predecessors, reset subgraphs, and runtime breakpoints accurately", () => {
    const wf: WorkflowIr = {
      schema_version: "zhuye-flow/v1",
      key: "dag-interactive-test",
      name: "DAG Test",
      description: "",
      defaults: {},
      nodes: [
        { id: "plan", title: "Plan", kind: "task", interaction: { pause_after: true } },
        { id: "impl", title: "Implement", kind: "agent" },
        { id: "docs", title: "Docs", kind: "task" },
        { id: "review", title: "Review", kind: "agent" },
        { id: "deploy", title: "Deploy", kind: "task" },
      ],
      edges: [
        { source: "plan", target: "impl", condition: { type: "on_success" } },
        { source: "plan", target: "docs", condition: { type: "on_success" } },
        { source: "impl", target: "review", condition: { type: "on_success" } },
        { source: "review", target: "deploy", condition: { type: "on_success" } },
      ],
      finally_nodes: [],
    };

    const preds = computePredecessorIds(wf, "review", true);
    expect(preds.predecessors).toEqual(["review", "impl", "plan"]);
    expect(preds.distanceMap).toEqual({ review: 0, impl: 1, plan: 2 });
    expect(preds.predecessors).not.toContain("deploy");
    expect(preds.predecessors).not.toContain("docs");

    const resetFromImpl = computeResetSubgraphIds(
      wf.edges,
      wf.nodes.map((n) => n.id),
      "impl",
    );
    expect(resetFromImpl).toEqual(["impl", "review", "deploy"]);
    expect(resetFromImpl).not.toContain("docs");
    expect(resetFromImpl).not.toContain("plan");

    const bp1 = toggleRuntimeBreakpoint(undefined, "before", "impl");
    expect(bp1).toEqual({ before: ["impl"], after: [] });
    const bp2 = toggleRuntimeBreakpoint(bp1, "after", "review");
    expect(bp2).toEqual({ before: ["impl"], after: ["review"] });
    const bp3 = toggleRuntimeBreakpoint(bp2, "before", "impl");
    expect(bp3).toEqual(buildRuntimeBreakpoints([], ["review"]));

    const graph = irToFlowGraph(wf, { plan: "paused", impl: "waiting_input" });
    const planNode = graph.nodes.find((n) => n.id === "plan");
    const implNode = graph.nodes.find((n) => n.id === "impl");
    expect(planNode?.data.liveStatus).toBe("paused");
    expect(planNode?.data.spec.interaction?.pause_after).toBe(true);
    expect(implNode?.data.liveStatus).toBe("waiting_input");
  });
});
