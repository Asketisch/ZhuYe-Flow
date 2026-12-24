import { describe, expect, it } from "vitest";
import { buildSwimlaneModel, formatCompactDuration, formatSecondsClock } from "./swimlaneModel";
import type { NodeRunRecord, WorkflowIr } from "../../types/flow";
import type { RunManagerOverview } from "../../types/flowExt";

const BASE_IR: WorkflowIr = {
  schema_version: "v1",
  key: "feature-delivery",
  name: "Feature Delivery SOP",
  description: "",
  defaults: {},
  nodes: [
    {
      id: "plan",
      title: "Plan issue",
      kind: "agent",
      role_ref: "architect-planner",
      policy: {},
    },
    {
      id: "build",
      title: "Implement feature",
      kind: "agent",
      role_ref: "backend-implementer",
      policy: {},
    },
    {
      id: "review",
      title: "Cross review",
      kind: "agent",
      role_ref: "independent-reviewer",
      policy: { reject_to: "build", max_reworks: 3 },
    },
    {
      id: "approve",
      title: "Release approval",
      kind: "approval",
      reject_to: "build",
      policy: {},
    },
  ],
  edges: [],
  finally_nodes: [
    {
      id: "wrap",
      title: "Delivery summary",
      kind: "task",
      executor: "transform",
    },
  ],
};

function mkNodeRun(
  node_id: string,
  attempt: number,
  status: string,
  started_at: string,
  finished_at: string | null,
  extra?: Partial<NodeRunRecord>,
): NodeRunRecord {
  return {
    id: `${node_id}-${attempt}`,
    run_id: "run-1",
    node_id,
    attempt,
    rework_count: attempt > 1 ? attempt - 1 : 0,
    status,
    is_finally: false,
    outputs: {},
    started_at,
    finished_at,
    ...extra,
  };
}

describe("SopSwimlaneCard view model", () => {
  it("formats compact durations and clock ticks cleanly", () => {
    expect(formatCompactDuration(420)).toBe("420 ms");
    expect(formatCompactDuration(11000)).toBe("11 s");
    expect(formatCompactDuration(125000)).toBe("2m 5s");
    expect(formatSecondsClock(75)).toBe("1:15");
  });

  it("derives role lanes, sequential handoffs, and planned placeholders when edges are omitted", () => {
    const model = buildSwimlaneModel({
      title: "Feature Delivery SOP",
      status: "running",
      ir: BASE_IR,
      nodeRuns: [
        mkNodeRun("plan", 1, "succeeded", "2026-12-24T10:00:00Z", "2026-12-24T10:00:05Z", { duration_ms: 5000 }),
        mkNodeRun("build", 1, "running", "2026-12-24T10:00:06Z", null),
      ],
      startedAt: "2026-12-24T10:00:00Z",
      nowMs: Date.parse("2026-12-24T10:00:14Z"),
      axisMode: "hybrid",
    });

    // 顺序：planner -> backend-implementer -> reviewer -> approval -> finally task
    expect(model.lanes.map((l) => l.id)).toEqual([
      "architect-planner",
      "backend-implementer",
      "independent-reviewer",
      "human_approval",
      "finally:transform",
    ]);
    expect(model.activeLaneId).toBe("backend-implementer");
    expect(model.activeStepLabel).toBe("Implement feature");
    expect(model.elapsedMs).toBe(14000);
    expect(model.steps.some((s) => s.nodeId === "review" && s.isPlannedPlaceholder)).toBe(true);
    expect(model.handoffs.some((h) => h.fromKey === "plan#1" && h.toKey === "build#1" && h.active)).toBe(true);
    expect(model.handoffs.some((h) => h.fromKey === "build#1" && h.toKey === "review#plan" && !h.active)).toBe(true);
    expect(model.handoffs.some((h) => h.fromKey === "approve#plan" && h.toKey === "wrap#plan")).toBe(true);
  });

  it("expands multi-attempt rework loops chronologically without overlapping on the same lane", () => {
    const model = buildSwimlaneModel({
      title: "Rework Run",
      status: "running",
      ir: BASE_IR,
      nodeRuns: [
        mkNodeRun("plan", 1, "succeeded", "2026-12-24T10:00:00Z", "2026-12-24T10:00:02Z"),
        mkNodeRun("build", 1, "succeeded", "2026-12-24T10:00:02Z", "2026-12-24T10:00:12Z"),
        mkNodeRun("review", 1, "failed", "2026-12-24T10:00:12Z", "2026-12-24T10:00:16Z"),
        mkNodeRun("build", 2, "running", "2026-12-24T10:00:17Z", null),
      ],
      startedAt: "2026-12-24T10:00:00Z",
      nowMs: Date.parse("2026-12-24T10:00:22Z"),
    });

    const b1 = model.steps.find((s) => s.key === "build#1")!;
    const b2 = model.steps.find((s) => s.key === "build#2")!;
    expect(b1).toBeTruthy();
    expect(b2).toBeTruthy();
    expect(b2.isRework).toBe(true);
    expect(b2.layoutLeftPx).toBeGreaterThanOrEqual(b1.layoutLeftPx + b1.layoutWidthPx);
    expect(
      model.handoffs.some(
        (h) => h.kind === "reject_loop" && h.fromKey === "review#1" && h.toKey === "build#2" && h.active,
      ),
    ).toBe(true);
  });

  it("enforces minimum clickable width for ultra-short tasks in hybrid mode and supports equal stage layout", () => {
    const shortIr: WorkflowIr = {
      schema_version: "v1",
      key: "mixed-duration",
      name: "Mixed Duration",
      description: "",
      defaults: {},
      nodes: [
        { id: "prep", title: "Fast shell", kind: "task", executor: "shell" },
        { id: "agent_work", title: "Long agent", kind: "agent", role_ref: "backend-implementer" },
      ],
      edges: [],
      finally_nodes: [],
    };
    const runs: NodeRunRecord[] = [
      mkNodeRun("prep", 1, "succeeded", "2026-12-24T10:00:00Z", "2026-12-24T10:00:00.200Z", { duration_ms: 200 }),
      mkNodeRun("agent_work", 1, "succeeded", "2026-12-24T10:00:01Z", "2026-12-24T10:10:01Z", { duration_ms: 600000 }),
    ];

    const hybrid = buildSwimlaneModel({
      title: "Mixed",
      status: "succeeded",
      ir: shortIr,
      nodeRuns: runs,
      startedAt: "2026-12-24T10:00:00Z",
      finishedAt: "2026-12-24T10:10:01Z",
      axisMode: "hybrid",
    });
    const prepH = hybrid.steps.find((s) => s.key === "prep#1")!;
    const agentH = hybrid.steps.find((s) => s.key === "agent_work#1")!;
    expect(prepH.layoutWidthPx).toBeGreaterThanOrEqual(88);
    expect(agentH.layoutWidthPx).toBeGreaterThan(prepH.layoutWidthPx);

    const equal = buildSwimlaneModel({
      title: "Mixed",
      status: "succeeded",
      ir: shortIr,
      nodeRuns: runs,
      startedAt: "2026-12-24T10:00:00Z",
      finishedAt: "2026-12-24T10:10:01Z",
      axisMode: "equal",
    });
    const prepE = equal.steps.find((s) => s.key === "prep#1")!;
    const agentE = equal.steps.find((s) => s.key === "agent_work#1")!;
    expect(prepE.layoutWidthPx).toBe(agentE.layoutWidthPx);
  });

  it("pins Manager lane at the top and wires intervention handoffs when manager is enabled", () => {
    const managerOverview: RunManagerOverview = {
      run_id: "run-1",
      manager_spec: { enabled: true, on_node_failure: true, on_workflow_complete: true },
      has_cache_file: false,
      summary: {
        total_reports: 1,
        ok_reports: 0,
        failed_reports: 1,
        total_interventions: 1,
        failure_interventions: 1,
        next_steps: [],
      },
      interventions: [
        {
          id: "iv-1",
          run_id: "run-1",
          seq: 1,
          trigger_kind: "node_failed",
          trigger_node_id: "build",
          trigger_node_attempt: 1,
          status: "decided",
          harness: "zhuye",
          cached_report_count: 1,
          decision_action: "retry",
          next_steps: [],
          usage: {},
          started_at: "2026-12-24T10:00:10Z",
          finished_at: "2026-12-24T10:00:12Z",
        },
      ],
      reports: [],
    };

    const model = buildSwimlaneModel({
      title: "Managed SOP",
      status: "running",
      ir: BASE_IR,
      nodeRuns: [
        mkNodeRun("plan", 1, "succeeded", "2026-12-24T10:00:00Z", "2026-12-24T10:00:03Z"),
        mkNodeRun("build", 1, "failed", "2026-12-24T10:00:03Z", "2026-12-24T10:00:09Z"),
        mkNodeRun("build", 2, "running", "2026-12-24T10:00:13Z", null),
      ],
      managerOverview,
      startedAt: "2026-12-24T10:00:00Z",
      nowMs: Date.parse("2026-12-24T10:00:18Z"),
    });

    expect(model.lanes[0].id).toBe("manager");
    expect(model.steps.some((s) => s.key === "manager#1" && s.isManagerIntervention)).toBe(true);
    expect(model.handoffs.some((h) => h.fromKey === "build#1" && h.toKey === "manager#1" && h.kind === "failure")).toBe(true);
    expect(model.handoffs.some((h) => h.fromKey === "manager#1" && h.toKey === "build#2" && h.kind === "reject_loop")).toBe(true);
  });

  it("handles parallel branches fanning out from the same predecessor cleanly", () => {
    const parallelIr: WorkflowIr = {
      schema_version: "v1",
      key: "parallel-sop",
      name: "Parallel SOP",
      description: "",
      defaults: {},
      nodes: [
        { id: "spec", title: "Spec", kind: "agent", role_ref: "product-analyst" },
        { id: "fe", title: "Frontend", kind: "agent", role_ref: "frontend-implementer" },
        { id: "be", title: "Backend", kind: "agent", role_ref: "backend-implementer" },
        { id: "qa", title: "QA", kind: "agent", role_ref: "qa-verifier" },
      ],
      edges: [
        { source: "spec", target: "fe", condition: { type: "on_success" } },
        { source: "spec", target: "be", condition: { type: "on_success" } },
        { source: "fe", target: "qa", condition: { type: "on_success" } },
        { source: "be", target: "qa", condition: { type: "on_success" } },
      ],
      finally_nodes: [],
    };
    const model = buildSwimlaneModel({
      title: "Parallel SOP",
      status: "running",
      ir: parallelIr,
      nodeRuns: [
        mkNodeRun("spec", 1, "succeeded", "2026-12-24T10:00:00Z", "2026-12-24T10:00:04Z"),
        mkNodeRun("fe", 1, "running", "2026-12-24T10:00:05Z", null),
        mkNodeRun("be", 1, "running", "2026-12-24T10:00:05Z", null),
      ],
      startedAt: "2026-12-24T10:00:00Z",
      nowMs: Date.parse("2026-12-24T10:00:12Z"),
    });

    const fe = model.steps.find((s) => s.key === "fe#1")!;
    const be = model.steps.find((s) => s.key === "be#1")!;
    expect(fe.layoutLeftPx).toBe(be.layoutLeftPx);
    expect(model.handoffs.filter((h) => h.fromKey === "spec#1")).toHaveLength(2);
    expect(model.handoffs.filter((h) => h.toKey === "qa#plan")).toHaveLength(2);
  });
});
