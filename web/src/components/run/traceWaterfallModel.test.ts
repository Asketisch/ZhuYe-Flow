import { describe, expect, it } from "vitest";
import type { AgentTraceItem } from "../../types/flowExt";
import { buildTraceWaterfall, formatSpanDuration } from "./traceWaterfallModel";

function mkItem(overrides: Partial<AgentTraceItem> & { seq: number; created_at: string }): AgentTraceItem {
  return {
    kind: "tool_call",
    title: `step-${overrides.seq}`,
    truncated: false,
    payload: {},
    ...overrides,
  };
}

describe("buildTraceWaterfall", () => {
  it("handles empty trace gracefully", () => {
    const model = buildTraceWaterfall([]);
    expect(model.spans).toEqual([]);
    expect(model.gaps).toEqual([]);
    expect(model.slowestSpanId).toBeNull();
  });

  it("computes nested depth, slowest explicit span, and untracked gaps", () => {
    const items: AgentTraceItem[] = [
      mkItem({
        seq: 1,
        span_id: "root",
        kind: "phase",
        title: "Plan",
        created_at: "2026-12-28T00:00:00.200Z",
        payload: { duration_ms: 200, input_tokens: 100, output_tokens: 50, cost_usd: 0.002 },
      }),
      mkItem({
        seq: 2,
        span_id: "child-1",
        parent_span_id: "root",
        kind: "tool_call",
        title: "Cargo Test",
        created_at: "2026-12-28T00:00:02.500Z",
        payload: { duration_ms: 1200, exit_code: 0 },
      }),
      mkItem({
        seq: 3,
        span_id: "child-2",
        parent_span_id: "child-1",
        kind: "error",
        title: "Lint Failed",
        created_at: "2026-12-28T00:00:03.000Z",
        payload: { duration_ms: 150, exit_code: 1 },
      }),
    ];

    const model = buildTraceWaterfall(items, 500);
    expect(model.spans).toHaveLength(3);
    expect(model.spans[0].depth).toBe(0);
    expect(model.spans[1].depth).toBe(1);
    expect(model.spans[2].depth).toBe(2);
    expect(model.slowestSpanId).toBe("child-1");
    expect(model.spans[1].isSlowest).toBe(true);
    expect(model.spans[2].hasError).toBe(true);
    expect(model.totalTokensIn).toBe(100);
    expect(model.totalTokensOut).toBe(50);
    expect(model.totalCostUsd).toBeCloseTo(0.002);
    // originMs 为 0.200Z：span1=[0, 200]、span2=[1100, 2300]，未追踪间隙为 900ms
    expect(model.gaps).toHaveLength(1);
    expect(model.gaps[0].durationMs).toBe(900);
  });

  it("marks missing duration_ms spans as estimated", () => {
    const items: AgentTraceItem[] = [
      mkItem({ seq: 1, title: "Think", kind: "thinking", created_at: "2026-12-28T00:00:00.000Z" }),
      mkItem({ seq: 2, title: "Reply", kind: "message", created_at: "2026-12-28T00:00:00.800Z" }),
    ];
    const model = buildTraceWaterfall(items);
    expect(model.spans[0].estimated).toBe(true);
    expect(model.spans[0].durationMs).toBe(800);
  });

  it("formats compact durations", () => {
    expect(formatSpanDuration(420)).toBe("420ms");
    expect(formatSpanDuration(2400)).toBe("2.4s");
    expect(formatSpanDuration(75000)).toBe("1m 15s");
  });
});
