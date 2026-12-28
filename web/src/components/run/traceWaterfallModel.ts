import type { AgentTraceItem } from "../../types/flowExt";

export interface WaterfallSpan {
  id: string;
  seq: number;
  kind: string;
  title: string;
  detail: string | null;
  attempt: number | null;
  stream: string | null;
  truncated: boolean;
  depth: number;
  startMs: number;
  endMs: number;
  durationMs: number;
  estimated: boolean;
  isRunning: boolean;
  isSlowest: boolean;
  hasError: boolean;
  exitCode: number | null;
  tokensIn: number;
  tokensOut: number;
  costUsd: number;
  payload: Record<string, unknown>;
  createdAt: string;
}

export interface WaterfallGap {
  id: string;
  startMs: number;
  endMs: number;
  durationMs: number;
}

export interface TraceWaterfallModel {
  spans: WaterfallSpan[];
  gaps: WaterfallGap[];
  originMs: number;
  totalDurationMs: number;
  slowestSpanId: string | null;
  totalTokensIn: number;
  totalTokensOut: number;
  totalCostUsd: number;
}

function asNum(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
}

function parseIsoMs(iso: string, fallback: number): number {
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : fallback;
}

function readUsage(payload: Record<string, unknown>): { inTok: number; outTok: number; cost: number } {
  const usage =
    payload.usage && typeof payload.usage === "object"
      ? (payload.usage as Record<string, unknown>)
      : payload;
  const inTok = asNum(usage.input_tokens) ?? asNum(payload.tokens_in) ?? 0;
  const outTok = asNum(usage.output_tokens) ?? asNum(payload.tokens_out) ?? 0;
  const cost = asNum(usage.cost_usd) ?? asNum(payload.cost_usd) ?? 0;
  return { inTok, outTok, cost };
}

/**
 * 将平铺的 AgentTraceItem 列表转换为按时间轴对齐的嵌套瀑布模型。
 *
 * 兼容历史/流式记录：若缺失 `duration_ms`，按相邻事件间隔或最小可见时长估算并标注 `estimated`。
 */
export function buildTraceWaterfall(
  items: AgentTraceItem[],
  gapThresholdMs = 500,
): TraceWaterfallModel {
  if (items.length === 0) {
    return {
      spans: [],
      gaps: [],
      originMs: 0,
      totalDurationMs: 0,
      slowestSpanId: null,
      totalTokensIn: 0,
      totalTokensOut: 0,
      totalCostUsd: 0,
    };
  }

  const ordered = [...items].sort((a, b) => {
    const ta = parseIsoMs(a.created_at, a.seq);
    const tb = parseIsoMs(b.created_at, b.seq);
    return ta !== tb ? ta - tb : a.seq - b.seq;
  });

  const timestamps = ordered.map((it, idx) => parseIsoMs(it.created_at, idx * 100));
  const originMs = Math.min(...timestamps);

  const bySpanId = new Map<string, AgentTraceItem>();
  for (const it of ordered) {
    if (it.span_id) {
      bySpanId.set(it.span_id, it);
    }
  }

  const depthCache = new Map<string, number>();
  const resolveDepth = (it: AgentTraceItem, visiting = new Set<string>()): number => {
    if (!it.parent_span_id) return 0;
    const key = it.span_id || `seq:${it.seq}`;
    const cached = depthCache.get(key);
    if (cached !== undefined) return cached;
    if (visiting.has(it.parent_span_id)) return 0;
    const parent = bySpanId.get(it.parent_span_id);
    if (!parent) return 0;
    visiting.add(it.parent_span_id);
    const depth = Math.min(6, resolveDepth(parent, visiting) + 1);
    depthCache.set(key, depth);
    return depth;
  };

  let maxEndRel = 0;
  let totalTokensIn = 0;
  let totalTokensOut = 0;
  let totalCostUsd = 0;

  const rawSpans: WaterfallSpan[] = ordered.map((it, idx) => {
    const payload = it.payload ?? {};
    const explicitDur = asNum(payload.duration_ms);
    const eventMs = timestamps[idx] - originMs;
    const nextMs = idx + 1 < timestamps.length ? timestamps[idx + 1] - originMs : eventMs;
    const statusStr = typeof payload.status === "string" ? payload.status : "";
    const isRunning = statusStr === "running" || statusStr === "in_progress";
    const exitCode = typeof payload.exit_code === "number" ? payload.exit_code : null;
    const hasError = it.kind === "error" || (exitCode !== null && exitCode !== 0);

    let startMs = eventMs;
    let durationMs = explicitDur ?? 0;
    let estimated = false;

    if (explicitDur !== null) {
      // 若记录时间戳为完成时刻且显式给出耗时，则向前推导起算点，避免总轴虚高
      const candidateStart = eventMs - explicitDur;
      if (candidateStart >= 0) {
        startMs = candidateStart;
      }
      durationMs = Math.max(1, explicitDur);
    } else {
      estimated = true;
      const inferred = Math.max(1, Math.min(2_000, nextMs - eventMs || 40));
      durationMs = inferred;
    }

    const endMs = startMs + durationMs;
    if (endMs > maxEndRel) maxEndRel = endMs;

    const usage = readUsage(payload);
    totalTokensIn += usage.inTok;
    totalTokensOut += usage.outTok;
    totalCostUsd += usage.cost;

    return {
      id: it.span_id || `seq-${it.seq}`,
      seq: it.seq,
      kind: it.kind,
      title: it.title,
      detail: it.detail ?? null,
      attempt: it.attempt ?? null,
      stream: it.stream ?? null,
      truncated: it.truncated,
      depth: resolveDepth(it),
      startMs,
      endMs,
      durationMs,
      estimated,
      isRunning,
      isSlowest: false,
      hasError,
      exitCode,
      tokensIn: usage.inTok,
      tokensOut: usage.outTok,
      costUsd: usage.cost,
      payload,
      createdAt: it.created_at,
    };
  });

  // 识别最长显式耗时 span（无显式耗时时退回最大时长）
  const candidates = rawSpans.some((s) => !s.estimated)
    ? rawSpans.filter((s) => !s.estimated)
    : rawSpans;
  let slowest: WaterfallSpan | null = null;
  for (const sp of candidates) {
    if (!slowest || sp.durationMs > slowest.durationMs) {
      slowest = sp;
    }
  }
  const slowestSpanId = slowest && slowest.durationMs > 0 ? slowest.id : null;
  if (slowestSpanId) {
    for (const sp of rawSpans) {
      if (sp.id === slowestSpanId) {
        sp.isSlowest = true;
      }
    }
  }

  // 合并重叠区间后识别未追踪间隙（gap）
  const sortedRanges = rawSpans
    .map((s) => [s.startMs, s.endMs] as const)
    .sort((a, b) => a[0] - b[0]);
  const gaps: WaterfallGap[] = [];
  let cursor = sortedRanges[0][1];
  for (let i = 1; i < sortedRanges.length; i++) {
    const [s, e] = sortedRanges[i];
    if (s - cursor >= gapThresholdMs) {
      gaps.push({
        id: `gap-${i}-${cursor}`,
        startMs: cursor,
        endMs: s,
        durationMs: s - cursor,
      });
    }
    if (e > cursor) cursor = e;
  }

  return {
    spans: rawSpans,
    gaps,
    originMs,
    totalDurationMs: Math.max(1, maxEndRel),
    slowestSpanId,
    totalTokensIn,
    totalTokensOut,
    totalCostUsd,
  };
}

export function formatSpanDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)}ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)}s`;
  const m = Math.floor(s / 60);
  return `${m}m ${Math.round(s % 60)}s`;
}
