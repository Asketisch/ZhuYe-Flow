export interface TraceLogEntry {
  id: string;
  nodeId: string;
  stage: "agent" | "human_input" | "retry" | "subflow" | "parallel" | "default";
  title: string;
  status: string;
  durationMs?: number | null;
  detail?: string;
  attempt?: number;
}

export interface FormattedTraceGroup {
  groupKey: string;
  label: string;
  stage: TraceLogEntry["stage"];
  collapsible: boolean;
  items: TraceLogEntry[];
}

const STAGE_ORDER: TraceLogEntry["stage"][] = [
  "agent",
  "human_input",
  "retry",
  "subflow",
  "parallel",
  "default",
];

const STAGE_LABELS: Record<TraceLogEntry["stage"], string> = {
  agent: "Agent 推理与工具调用",
  human_input: "人工输入与审批",
  retry: "重试与返工",
  subflow: "子流程与循环",
  parallel: "并行块执行导轨",
  default: "常规步骤",
};

/**
 * 纯函数五阶段日志折叠：按「Agent → 人工输入 → 重试 → 子流 → 并行」固定顺序归拢，
 * 降低长运行时间线的视觉噪音。
 */
export function formatTraceLogGroups(entries: TraceLogEntry[]): FormattedTraceGroup[] {
  const buckets = new Map<TraceLogEntry["stage"], TraceLogEntry[]>();
  for (const e of entries) {
    const stage: TraceLogEntry["stage"] =
      e.attempt && e.attempt > 1 ? "retry" : e.stage || "default";
    const list = buckets.get(stage) ?? [];
    list.push(e);
    buckets.set(stage, list);
  }
  const out: FormattedTraceGroup[] = [];
  for (const stage of STAGE_ORDER) {
    const list = buckets.get(stage);
    if (!list || list.length === 0) continue;
    out.push({
      groupKey: stage,
      label: STAGE_LABELS[stage],
      stage,
      collapsible: stage !== "human_input" && list.length > 1,
      items: list,
    });
  }
  return out;
}
