import { describe, expect, it } from "vitest";
import type { WorkflowIr } from "../types/flow";
import { collectAvailableVariables, renameNodeIdAtomically, rewriteNodeRefsInString } from "./variableRefs";

const SAMPLE_IR: WorkflowIr = {
  schema_version: "v1",
  key: "demo",
  name: "Demo",
  description: "",
  metadata: {},
  defaults: { env: "staging" },
  sandbox: { mode: "ephemeral", driver: "auto" },
  nodes: [
    {
      id: "plan",
      title: "方案规划",
      kind: "agent",
      harness: "mock",
      enabled: true,
      config: {},
      inject_variables: { plan_tag: "v1" },
      artifact_outputs: [{ name: "design_doc", path: "design.md", required: false }],
      join_rule: "all_success",
      policy: {},
    },
    {
      id: "build",
      title: "编码构建",
      kind: "agent",
      harness: "mock",
      node_prompt: "依据 {{ nodes.plan.final_output }} 与 {{ nodes.plan_v2.summary }} 与 {{ my_nodes.plan.x }}",
      enabled: true,
      config: { cmd: "echo {{ nodes.plan.summary }}" },
      inject_variables: {},
      artifact_outputs: [],
      join_rule: "all_success",
      policy: { reject_to: "plan" },
    },
  ],
  edges: [{ id: "e1", source: "plan", target: "build", condition: { type: "on_success" } }],
  finally_nodes: [],
};

describe("variableRefs", () => {
  it("rewrites exact node references without touching prefix collisions", () => {
    const res = rewriteNodeRefsInString(
      "{{ nodes.plan.summary }} {{ nodes.plan_v2.summary }} {{ nodes.plan-extra.x }} {{ my_nodes.plan.x }}",
      "plan",
      "architect",
    );
    expect(res.count).toBe(1);
    expect(res.text).toBe(
      "{{ nodes.architect.summary }} {{ nodes.plan_v2.summary }} {{ nodes.plan-extra.x }} {{ my_nodes.plan.x }}",
    );
  });

  it("collects upstream outputs, artifacts and promoted variables", () => {
    const vars = collectAvailableVariables(SAMPLE_IR, "build");
    expect(vars.some((v) => v.expression === "{{ nodes.plan.final_output }}")).toBe(true);
    expect(vars.some((v) => v.expression === "{{ nodes.plan.artifacts.design_doc }}")).toBe(true);
    expect(vars.some((v) => v.expression === "{{ plan_tag }}")).toBe(true);
    expect(vars.some((v) => v.expression === "{{ env }}")).toBe(true);
  });

  it("atomically renames node id across prompts, config, edges and reject_to", () => {
    const { ir, refRewriteCount } = renameNodeIdAtomically(SAMPLE_IR, "plan", "spec");
    expect(refRewriteCount).toBe(2);
    expect(ir.nodes[0].id).toBe("spec");
    expect(ir.edges[0].source).toBe("spec");
    expect(ir.nodes[1].policy?.reject_to).toBe("spec");
    expect(ir.nodes[1].node_prompt).toContain("nodes.spec.final_output");
    expect(ir.nodes[1].node_prompt).toContain("nodes.plan_v2.summary");
    expect(ir.nodes[1].node_prompt).toContain("my_nodes.plan.x");
  });
});
