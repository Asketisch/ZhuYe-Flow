import { describe, expect, it } from "vitest";
import { formatTraceLogGroups } from "./formatTraceLog";

describe("formatTraceLogGroups", () => {
  it("groups entries in canonical five-stage order and flags retries", () => {
    const groups = formatTraceLogGroups([
      { id: "1", nodeId: "n1", stage: "parallel", title: "并行分支 A", status: "ok" },
      { id: "2", nodeId: "n2", stage: "agent", title: "规划节点", status: "ok", attempt: 2 },
      { id: "3", nodeId: "n3", stage: "human_input", title: "审批确认", status: "waiting" },
      { id: "4", nodeId: "n4", stage: "agent", title: "编码节点", status: "ok" },
    ]);
    expect(groups.map((g) => g.stage)).toEqual(["agent", "human_input", "retry", "parallel"]);
    expect(groups.find((g) => g.stage === "retry")?.items[0].nodeId).toBe("n2");
  });
});
