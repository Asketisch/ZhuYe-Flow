/**
 * SOP 实时泳道卡片（Swimlane Card）纯函数视图模型构建器。
 *
 * 将 WorkflowIr、NodeRunRecord 历史轮次、RunProgressOverview 与可选的管理 Agent 介入记录
 * 投影为带时间轴坐标、正交交接连线与返工环切片的泳道渲染数据（零 React 依赖，便于单测）。
 */

import { effectiveEdgesForIr } from "../../studio/graphCodec";
import type { NodeRunRecord, NodeSpec, WorkflowIr } from "../../types/flow";
import type { RunManagerOverview, RunProgressOverview } from "../../types/flowExt";

export type SwimlaneAxisMode = "hybrid" | "equal";

export type SwimlaneGlyph =
  | "orchestrator"
  | "builder"
  | "reviewer"
  | "qa"
  | "task"
  | "approval"
  | "subflow";

export interface SwimlaneAgent {
  /** 稳定泳道键（role_ref / task:{executor} / human_approval / sub_flow / manager） */
  id: string;
  label: string;
  kind: "agent" | "task" | "approval" | "sub_flow" | "manager";
  color: string;
  glyph: SwimlaneGlyph;
  order: number;
}

export interface SwimlaneStep {
  key: string;
  nodeId: string;
  attempt: number;
  label: string;
  laneId: string;
  laneIndex: number;
  nodeKind: string;
  status: string;
  isRework: boolean;
  isFinally: boolean;
  isPlannedPlaceholder: boolean;
  isManagerIntervention: boolean;
  activity: string | null;
  startSec: number;
  endSec: number | null;
  durationMs: number | null;
  layoutLeftPx: number;
  layoutWidthPx: number;
  /** 关联到本步骤的来源步骤 key 列表，供读屏与详情提示使用 */
  fromStepKeys: string[];
  topoDepth: number;
}

export interface SwimlaneHandoff {
  id: string;
  fromKey: string;
  toKey: string;
  fromLaneIdx: number;
  toLaneIdx: number;
  kind: "forward" | "reject_loop" | "failure";
  active: boolean;
}

export interface SwimlaneAxisTick {
  label: string;
  leftPx: number;
}

export interface SwimlaneModel {
  title: string;
  status: string;
  progressPct: number;
  elapsedMs: number;
  running: boolean;
  completedSteps: number;
  totalSteps: number;
  completedHandoffs: number;
  totalHandoffs: number;
  activeLaneId: string | null;
  activeStepLabel: string | null;
  lanes: SwimlaneAgent[];
  steps: SwimlaneStep[];
  handoffs: SwimlaneHandoff[];
  ticks: SwimlaneAxisTick[];
  playheadPx: number;
  canvasWidthPx: number;
  axisMode: SwimlaneAxisMode;
}

export interface BuildSwimlaneInput {
  title: string;
  status: string;
  ir: WorkflowIr;
  nodeRuns: NodeRunRecord[];
  progress?: RunProgressOverview | null;
  managerOverview?: RunManagerOverview | null;
  startedAt?: string | null;
  finishedAt?: string | null;
  nowMs?: number;
  axisMode?: SwimlaneAxisMode;
}

const TERMINAL_RUN_STATUSES = new Set(["succeeded", "failed", "cancelled"]);
const ACTIVE_NODE_STATUSES = new Set(["running", "waiting_approval", "waiting_input", "paused"]);
const COMPLETED_NODE_STATUSES = new Set(["succeeded", "skipped"]);

const ROLE_PRESETS: Record<string, { color: string; glyph: SwimlaneGlyph; order: number }> = {
  "product-analyst": { color: "var(--accent-primary)", glyph: "orchestrator", order: 10 },
  "architect-planner": { color: "var(--accent-primary)", glyph: "orchestrator", order: 15 },
  "backend-implementer": { color: "var(--text-primary)", glyph: "builder", order: 20 },
  "frontend-implementer": { color: "var(--text-primary)", glyph: "builder", order: 22 },
  "independent-reviewer": { color: "var(--text-secondary)", glyph: "reviewer", order: 30 },
  "qa-verifier": { color: "var(--text-secondary)", glyph: "qa", order: 32 },
};

const FALLBACK_COLORS = [
  "var(--accent-primary)",
  "var(--text-primary)",
  "var(--text-secondary)",
  "var(--text-muted)",
];

function parseMs(iso?: string | null): number | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  return Number.isFinite(t) ? t : null;
}

export function formatSecondsClock(sec: number): string {
  const safe = Math.max(0, Math.floor(sec));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function formatCompactDuration(ms: number): string {
  const safe = Math.max(0, ms);
  if (safe < 1000) return `${Math.round(safe)} ms`;
  const totalSec = Math.floor(safe / 1000);
  if (totalSec < 60) return `${totalSec} s`;
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  if (m < 60) return s > 0 ? `${m}m ${s}s` : `${m}m`;
  const h = Math.floor(m / 60);
  return `${h}h ${m % 60}m`;
}

function hashColor(key: string): string {
  let h = 0;
  for (let i = 0; i < key.length; i++) {
    h = (h * 31 + key.charCodeAt(i)) >>> 0;
  }
  return FALLBACK_COLORS[h % FALLBACK_COLORS.length];
}

function resolveLaneMeta(spec: NodeSpec, isFinally: boolean): SwimlaneAgent {
  if (spec.kind === "agent") {
    const roleKey = spec.role_ref?.trim();
    if (roleKey) {
      const preset = ROLE_PRESETS[roleKey];
      return {
        id: roleKey,
        label: roleKey,
        kind: "agent",
        color: preset?.color ?? hashColor(roleKey),
        glyph: preset?.glyph ?? "builder",
        order: preset?.order ?? 25,
      };
    }
    const harness = spec.harness?.trim() || "agent";
    return {
      id: `agent:${harness}`,
      label: harness,
      kind: "agent",
      color: hashColor(harness),
      glyph: "builder",
      order: 26,
    };
  }
  if (spec.kind === "approval") {
    return {
      id: "human_approval",
      label: "Approval",
      kind: "approval",
      color: "var(--status-warning)",
      glyph: "approval",
      order: 40,
    };
  }
  if (spec.kind === "sub_flow") {
    const ref = spec.workflow_ref?.trim() || spec.id;
    return {
      id: `sub_flow:${ref}`,
      label: ref,
      kind: "sub_flow",
      color: "var(--text-secondary)",
      glyph: "subflow",
      order: 50,
    };
  }
  if (spec.kind === "join") {
    return {
      id: "task:join",
      label: "Join",
      kind: "task",
      color: "var(--text-muted)",
      glyph: "task",
      order: 62,
    };
  }
  const exec = spec.executor?.trim() || "shell";
  return {
    id: isFinally ? `finally:${exec}` : `task:${exec}`,
    label: isFinally ? `Finally · ${exec}` : `Task · ${exec}`,
    kind: "task",
    color: "var(--text-muted)",
    glyph: "task",
    order: isFinally ? 70 : 60,
  };
}

/** 计算节点在 DAG 上的拓扑深度（带环保护，用于占位胶囊与等宽排布）。 */
function computeTopoDepths(ir: WorkflowIr): Map<string, number> {
  const edges = effectiveEdgesForIr(ir);
  const inMap = new Map<string, string[]>();
  const outMap = new Map<string, string[]>();
  for (const n of ir.nodes) {
    inMap.set(n.id, []);
    outMap.set(n.id, []);
  }
  for (const e of edges) {
    if (!inMap.has(e.target) || !outMap.has(e.source)) continue;
    inMap.get(e.target)!.push(e.source);
    outMap.get(e.source)!.push(e.target);
  }
  const depth = new Map<string, number>();
  const indeg = new Map<string, number>();
  const queue: string[] = [];
  for (const n of ir.nodes) {
    const d = inMap.get(n.id)?.length ?? 0;
    indeg.set(n.id, d);
    if (d === 0) {
      queue.push(n.id);
      depth.set(n.id, 0);
    }
  }
  while (queue.length > 0) {
    const cur = queue.shift()!;
    const cd = depth.get(cur) ?? 0;
    for (const nxt of outMap.get(cur) ?? []) {
      const nextDepth = Math.max(depth.get(nxt) ?? 0, cd + 1);
      depth.set(nxt, nextDepth);
      const rem = (indeg.get(nxt) ?? 1) - 1;
      indeg.set(nxt, rem);
      if (rem === 0) queue.push(nxt);
    }
  }
  // 处理回边或孤立节点的兜底顺序
  let fallback = 0;
  for (const n of ir.nodes) {
    if (!depth.has(n.id)) {
      depth.set(n.id, fallback);
    }
    fallback = Math.max(fallback, (depth.get(n.id) ?? 0) + 1);
  }
  const maxMainDepth = Math.max(0, ...Array.from(depth.values()));
  for (const fn of ir.finally_nodes) {
    depth.set(fn.id, maxMainDepth + 1);
  }
  return depth;
}

function estimateHybridWidth(step: SwimlaneStep, nowSec: number, minWidth: number): number {
  const attemptBonus = step.attempt > 1 && !step.isManagerIntervention ? 26 : 0;
  if (step.isPlannedPlaceholder) {
    return Math.max(minWidth, 108) + attemptBonus;
  }
  const end = step.endSec ?? Math.max(step.startSec, nowSec);
  const durSec = Math.max(0, end - step.startSec, (step.durationMs ?? 0) / 1000);
  // 对数/平方根混合压缩：让 1s 脚本与 10min Agent 同屏都可读且可点击
  const scaled = Math.sqrt(durSec + 0.6) * 26 + 52;
  return Math.round(Math.min(230, Math.max(minWidth, scaled)) + attemptBonus);
}

/**
 * 构建完整泳道模型。纯函数，不访问 DOM 或全局时钟（除非未传入 nowMs）。
 */
export function buildSwimlaneModel(input: BuildSwimlaneInput): SwimlaneModel {
  const {
    title,
    status,
    ir,
    nodeRuns,
    progress,
    managerOverview,
    startedAt,
    finishedAt,
    nowMs = Date.now(),
    axisMode = "hybrid",
  } = input;

  const running = !TERMINAL_RUN_STATUSES.has(status) && status !== "queued";
  const allSpecs: Array<{ spec: NodeSpec; isFinally: boolean }> = [
    ...ir.nodes.map((spec) => ({ spec, isFinally: false })),
    ...ir.finally_nodes.map((spec) => ({ spec, isFinally: true })),
  ];
  const specMap = new Map<string, { spec: NodeSpec; isFinally: boolean }>();
  for (const item of allSpecs) {
    specMap.set(item.spec.id, item);
  }

  // 1. 收集泳道并按协作顺序稳定排序
  const laneMap = new Map<string, SwimlaneAgent>();
  const laneFirstSeen = new Map<string, number>();
  let seenIdx = 0;
  const registerLane = (meta: SwimlaneAgent) => {
    if (!laneMap.has(meta.id)) {
      laneMap.set(meta.id, meta);
      laneFirstSeen.set(meta.id, seenIdx++);
    }
  };

  const hasManager = Boolean(managerOverview?.manager_spec?.enabled);
  const interventions = hasManager ? (managerOverview?.interventions ?? []) : [];
  if (hasManager) {
    registerLane({
      id: "manager",
      label: "Manager",
      kind: "manager",
      color: "var(--accent-primary)",
      glyph: "orchestrator",
      order: 0,
    });
  }

  const nodeLaneId = new Map<string, string>();
  for (const { spec, isFinally } of allSpecs) {
    if (spec.enabled === false) continue;
    const meta = resolveLaneMeta(spec, isFinally);
    registerLane(meta);
    nodeLaneId.set(spec.id, meta.id);
  }

  const lanes = Array.from(laneMap.values()).sort((a, b) => {
    if (a.order !== b.order) return a.order - b.order;
    return (laneFirstSeen.get(a.id) ?? 0) - (laneFirstSeen.get(b.id) ?? 0);
  });
  const laneIndexMap = new Map<string, number>();
  lanes.forEach((l, idx) => laneIndexMap.set(l.id, idx));

  // 2. 确定时间基准点与总耗时
  const timestampCandidates: number[] = [];
  const runStartMs = parseMs(startedAt);
  if (runStartMs !== null) timestampCandidates.push(runStartMs);
  for (const nr of nodeRuns) {
    const s = parseMs(nr.started_at);
    if (s !== null) timestampCandidates.push(s);
  }
  for (const iv of interventions) {
    const s = parseMs(iv.started_at);
    if (s !== null) timestampCandidates.push(s);
  }
  const baseStartMs = timestampCandidates.length > 0 ? Math.min(...timestampCandidates) : nowMs;
  const runEndMs = parseMs(finishedAt);
  const computedElapsedMs =
    runStartMs !== null
      ? Math.max(0, (runEndMs ?? nowMs) - runStartMs)
      : Math.max(0, progress?.elapsed_ms ?? 0);
  const elapsedMs = progress?.elapsed_ms !== undefined && progress?.elapsed_ms !== null && !running
    ? progress.elapsed_ms
    : computedElapsedMs;
  const nowSec = Math.max(0, elapsedMs / 1000);

  // 3. 构建步骤切片（按 attempt 展开返工轮次；未执行节点生成占位胶囊）
  const topoDepths = computeTopoDepths(ir);
  const runsByNode = new Map<string, NodeRunRecord[]>();
  for (const nr of nodeRuns) {
    const list = runsByNode.get(nr.node_id) ?? [];
    list.push(nr);
    runsByNode.set(nr.node_id, list);
  }
  for (const list of runsByNode.values()) {
    list.sort((a, b) => a.attempt - b.attempt);
  }

  const macroStatusMap = new Map<string, string>();
  const macroActivityMap = new Map<string, string | null>();
  if (progress) {
    for (const mn of [...progress.nodes, ...progress.finally_nodes]) {
      macroStatusMap.set(mn.node_id, mn.status);
      macroActivityMap.set(mn.node_id, mn.current_activity ?? null);
    }
  }

  const steps: SwimlaneStep[] = [];
  const stepByKey = new Map<string, SwimlaneStep>();
  const stepsByNode = new Map<string, SwimlaneStep[]>();

  const pushStep = (st: SwimlaneStep) => {
    steps.push(st);
    stepByKey.set(st.key, st);
    const list = stepsByNode.get(st.nodeId) ?? [];
    list.push(st);
    stepsByNode.set(st.nodeId, list);
  };

  for (const { spec, isFinally } of allSpecs) {
    if (spec.enabled === false) continue;
    const laneId = nodeLaneId.get(spec.id) ?? "task:shell";
    const laneIndex = laneIndexMap.get(laneId) ?? 0;
    const depth = topoDepths.get(spec.id) ?? 0;
    const attempts = runsByNode.get(spec.id) ?? [];

    if (attempts.length === 0) {
      const fallbackStatus = macroStatusMap.get(spec.id) ?? "pending";
      const isPlanned = !ACTIVE_NODE_STATUSES.has(fallbackStatus) && !COMPLETED_NODE_STATUSES.has(fallbackStatus) && fallbackStatus !== "failed";
      pushStep({
        key: `${spec.id}#plan`,
        nodeId: spec.id,
        attempt: 0,
        label: spec.title || spec.id,
        laneId,
        laneIndex,
        nodeKind: spec.kind,
        status: fallbackStatus,
        isRework: false,
        isFinally,
        isPlannedPlaceholder: isPlanned,
        isManagerIntervention: false,
        activity: macroActivityMap.get(spec.id) ?? null,
        startSec: nowSec + depth * 0.1,
        endSec: null,
        durationMs: null,
        layoutLeftPx: 0,
        layoutWidthPx: 96,
        fromStepKeys: [],
        topoDepth: depth,
      });
      continue;
    }

    for (const nr of attempts) {
      const sMs = parseMs(nr.started_at);
      const fMs = parseMs(nr.finished_at);
      const startSec = sMs !== null ? Math.max(0, (sMs - baseStartMs) / 1000) : Math.max(0, depth * 0.5);
      let endSec: number | null = null;
      if (fMs !== null) {
        endSec = Math.max(startSec, (fMs - baseStartMs) / 1000);
      } else if (nr.duration_ms != null && nr.duration_ms >= 0 && !ACTIVE_NODE_STATUSES.has(nr.status)) {
        endSec = startSec + nr.duration_ms / 1000;
      }
      const durationMs =
        nr.duration_ms != null && nr.duration_ms >= 0
          ? nr.duration_ms
          : endSec !== null
            ? Math.round((endSec - startSec) * 1000)
            : ACTIVE_NODE_STATUSES.has(nr.status)
              ? Math.round(Math.max(0, nowSec - startSec) * 1000)
              : null;

      pushStep({
        key: `${spec.id}#${nr.attempt}`,
        nodeId: spec.id,
        attempt: nr.attempt,
        label: spec.title || spec.id,
        laneId,
        laneIndex,
        nodeKind: spec.kind,
        status: nr.status,
        isRework: nr.attempt > 1 || nr.rework_count > 0,
        isFinally,
        isPlannedPlaceholder: false,
        isManagerIntervention: false,
        activity: nr.current_activity ?? macroActivityMap.get(spec.id) ?? null,
        startSec,
        endSec,
        durationMs,
        layoutLeftPx: 0,
        layoutWidthPx: 96,
        fromStepKeys: [],
        topoDepth: depth,
      });
    }
  }

  // 管理 Agent 介入事件投影到置顶 manager 泳道
  const managerLaneIdx = laneIndexMap.get("manager") ?? 0;
  for (const iv of interventions) {
    const sMs = parseMs(iv.started_at);
    const fMs = parseMs(iv.finished_at);
    const startSec = sMs !== null ? Math.max(0, (sMs - baseStartMs) / 1000) : nowSec;
    const endSec = fMs !== null ? Math.max(startSec, (fMs - baseStartMs) / 1000) : null;
    const trigAttempts = iv.trigger_node_id ? (stepsByNode.get(iv.trigger_node_id) ?? []) : [];
    const trigDepth = trigAttempts.length > 0 ? trigAttempts[trigAttempts.length - 1].topoDepth : 0;
    const key = `manager#${iv.seq}`;
    steps.push({
      key,
      nodeId: iv.trigger_node_id || "",
      attempt: iv.seq,
      label: iv.decision_action || iv.trigger_kind,
      laneId: "manager",
      laneIndex: managerLaneIdx,
      nodeKind: "manager",
      status: iv.status === "decided" ? "succeeded" : iv.status === "error" ? "failed" : "running",
      isRework: iv.trigger_kind === "node_failed",
      isFinally: false,
      isPlannedPlaceholder: false,
      isManagerIntervention: true,
      activity: typeof iv.decision_json?.reason === "string" ? iv.decision_json.reason : null,
      startSec,
      endSec,
      durationMs: endSec !== null ? Math.round((endSec - startSec) * 1000) : null,
      layoutLeftPx: 0,
      layoutWidthPx: 100,
      fromStepKeys: [],
      topoDepth: trigDepth + 0.5,
    });
    stepByKey.set(key, steps[steps.length - 1]);
  }

  // 4. 推导交接连线（正向边 + 失败分支 + 已触发的返工回跳 + 管理介入）
  const handoffs: SwimlaneHandoff[] = [];
  const handoffDedup = new Set<string>();
  const addHandoff = (from: SwimlaneStep, to: SwimlaneStep, kind: SwimlaneHandoff["kind"]) => {
    if (from.key === to.key) return;
    const id = `${from.key}->${to.key}:${kind}`;
    if (handoffDedup.has(id)) return;
    handoffDedup.add(id);
    const active = !to.isPlannedPlaceholder && to.status !== "pending";
    handoffs.push({
      id,
      fromKey: from.key,
      toKey: to.key,
      fromLaneIdx: from.laneIndex,
      toLaneIdx: to.laneIndex,
      kind,
      active,
    });
    if (!to.fromStepKeys.includes(from.key)) {
      to.fromStepKeys.push(from.key);
    }
  };

  const forwardEdges = effectiveEdgesForIr(ir);
  const nodesWithOut = new Set<string>();
  for (const e of forwardEdges) {
    const srcSteps = stepsByNode.get(e.source);
    const dstSteps = stepsByNode.get(e.target);
    if (!srcSteps?.length || !dstSteps?.length) continue;
    if (e.condition.type !== "on_failure") {
      nodesWithOut.add(e.source);
    }
    const edgeKind: SwimlaneHandoff["kind"] = e.condition.type === "on_failure" ? "failure" : "forward";
    // 为每个目标步骤选取时间上最近的已开始来源步骤（兜底首个占位步骤）
    for (const dst of dstSteps) {
      let chosen = srcSteps[0];
      if (!dst.isPlannedPlaceholder) {
        const earlier = srcSteps.filter((s) => !s.isPlannedPlaceholder && s.startSec <= dst.startSec + 0.05);
        if (earlier.length > 0) {
          chosen = earlier[earlier.length - 1];
        }
      } else {
        chosen = srcSteps[srcSteps.length - 1];
      }
      addHandoff(chosen, dst, edgeKind);
    }
  }

  // 主流程末尾连向已启用的收尾节点
  const firstFinally = ir.finally_nodes.find((fn) => fn.enabled !== false && stepsByNode.has(fn.id));
  if (firstFinally) {
    const finSteps = stepsByNode.get(firstFinally.id) ?? [];
    const sinkNodes = ir.nodes.filter((n) => n.enabled !== false && !nodesWithOut.has(n.id) && stepsByNode.has(n.id));
    for (const sink of sinkNodes) {
      const srcSteps = stepsByNode.get(sink.id)!;
      const srcLast = srcSteps[srcSteps.length - 1];
      const dstFirst = finSteps[0];
      if (srcLast && dstFirst) {
        addHandoff(srcLast, dstFirst, "forward");
      }
    }
  }

  // 已实际触发的 reject_to 返工回跳（避免未返工流程显示杂乱回边）
  for (const { spec } of allSpecs) {
    const rejectTarget = spec.reject_to || spec.policy?.reject_to;
    if (!rejectTarget) continue;
    const srcSteps = stepsByNode.get(spec.id);
    const dstSteps = stepsByNode.get(rejectTarget);
    if (!srcSteps?.length || !dstSteps?.length) continue;
    for (const dst of dstSteps) {
      if (dst.attempt <= 1) continue;
      const triggerCandidates = srcSteps.filter(
        (s) => !s.isPlannedPlaceholder && s.startSec <= dst.startSec + 0.05,
      );
      const trigger = triggerCandidates.length > 0 ? triggerCandidates[triggerCandidates.length - 1] : null;
      if (trigger) {
        addHandoff(trigger, dst, "reject_loop");
      }
    }
  }

  // 管理 Agent 介入交接连线
  for (const iv of interventions) {
    const ivStep = stepByKey.get(`manager#${iv.seq}`);
    if (!ivStep || !iv.trigger_node_id) continue;
    const trigSteps = stepsByNode.get(iv.trigger_node_id) ?? [];
    const matched =
      iv.trigger_node_attempt != null
        ? trigSteps.find((s) => s.attempt === iv.trigger_node_attempt)
        : trigSteps[trigSteps.length - 1];
    if (matched) {
      addHandoff(matched, ivStep, iv.trigger_kind === "node_failed" ? "failure" : "forward");
      const nextAttempt = trigSteps.find((s) => !s.isPlannedPlaceholder && s.startSec > ivStep.startSec + 0.01);
      if (nextAttempt) {
        addHandoff(ivStep, nextAttempt, "reject_loop");
      }
    }
  }

  // 5. 计算时间轴几何坐标（确保同泳道零重叠且交接折线留有间距）
  const LEFT_PAD = 16;
  const RIGHT_PAD = 36;
  const GAP_PX = 28;
  const MIN_PILL_PX = 108;
  const EQUAL_COL_W = 148;

  const execSteps = steps
    .filter((s) => !s.isPlannedPlaceholder)
    .sort((a, b) => a.startSec - b.startSec || a.topoDepth - b.topoDepth || a.attempt - b.attempt);
  const planSteps = steps
    .filter((s) => s.isPlannedPlaceholder)
    .sort((a, b) => a.topoDepth - b.topoDepth || a.laneIndex - b.laneIndex);

  let playheadPx = LEFT_PAD;
  const ticks: SwimlaneAxisTick[] = [];

  if (axisMode === "equal") {
    // 等宽模式：按拓扑与返工顺序分列，同泳道重复出现则自动后移一列
    const laneLastCol = new Map<number, number>();
    let maxCol = -1;
    for (const st of [...execSteps, ...planSteps]) {
      let col = Math.max(0, Math.round(st.topoDepth));
      const lastForLane = laneLastCol.get(st.laneIndex);
      if (lastForLane !== undefined && col <= lastForLane) {
        col = lastForLane + 1;
      }
      // 保证前驱步骤位于更左列
      for (const fk of st.fromStepKeys) {
        const from = stepByKey.get(fk);
        if (from && from.layoutWidthPx > 0 && !from.key.startsWith("manager#")) {
          const fromCol = Math.round((from.layoutLeftPx - LEFT_PAD) / (EQUAL_COL_W + GAP_PX));
          if (fromCol >= col && !st.isRework && !st.isManagerIntervention) {
            col = fromCol + 1;
          }
        }
      }
      st.layoutLeftPx = LEFT_PAD + col * (EQUAL_COL_W + GAP_PX);
      st.layoutWidthPx = EQUAL_COL_W;
      laneLastCol.set(st.laneIndex, col);
      maxCol = Math.max(maxCol, col);
      if (!st.isPlannedPlaceholder) {
        playheadPx = Math.max(playheadPx, st.layoutLeftPx + st.layoutWidthPx);
      }
    }
    for (let c = 0; c <= Math.max(0, maxCol); c++) {
      ticks.push({
        label: `S${c + 1}`,
        leftPx: LEFT_PAD + c * (EQUAL_COL_W + GAP_PX) + EQUAL_COL_W / 2,
      });
    }
  } else {
    // 混合模式（默认）：保留真实起止顺序，对短任务保底宽度并避免同泳道重叠
    const laneLastRight = new Map<number, number>();
    const nodeLatestRight = new Map<string, number>();

    for (const st of execSteps) {
      const width = estimateHybridWidth(st, nowSec, MIN_PILL_PX);
      let left = LEFT_PAD;
      // 如果存在已执行前驱，至少在最早触发来源的右侧留出呼吸间距（并发分支保持左对齐）
      const activePredRights = st.fromStepKeys
        .map((k) => stepByKey.get(k))
        .filter((p): p is SwimlaneStep => Boolean(p && !p.isPlannedPlaceholder && p.startSec <= st.startSec + 0.05))
        .map((p) => {
          // 并发交叠：若子任务在父任务结束前已启动，允许从父任务中段偏移出发
          const parentEnd = p.endSec ?? nowSec;
          if (st.startSec < parentEnd - 0.1 && parentEnd > p.startSec) {
            const ratio = Math.max(0.25, Math.min(0.9, (st.startSec - p.startSec) / (parentEnd - p.startSec)));
            return p.layoutLeftPx + p.layoutWidthPx * ratio;
          }
          return p.layoutLeftPx + p.layoutWidthPx + GAP_PX;
        });
      if (activePredRights.length > 0) {
        left = Math.max(left, ...activePredRights);
      }
      // 同一泳道绝不允许重叠
      const prevLaneRight = laneLastRight.get(st.laneIndex);
      if (prevLaneRight !== undefined) {
        left = Math.max(left, prevLaneRight + 20);
      }
      // 同一节点多轮返工严格向右递进
      const prevNodeRight = nodeLatestRight.get(st.nodeId);
      if (prevNodeRight !== undefined && !st.isManagerIntervention) {
        left = Math.max(left, prevNodeRight + GAP_PX);
      }

      st.layoutLeftPx = Math.round(left);
      st.layoutWidthPx = width;
      laneLastRight.set(st.laneIndex, st.layoutLeftPx + width);
      if (!st.isManagerIntervention) {
        nodeLatestRight.set(st.nodeId, st.layoutLeftPx + width);
      }
      playheadPx = Math.max(playheadPx, st.layoutLeftPx + width);
    }

    // 游标右侧铺开未开始的占位胶囊
    const planAnchor = execSteps.length > 0 ? playheadPx + GAP_PX : LEFT_PAD;
    const minPlanDepth = planSteps.length > 0 ? Math.min(...planSteps.map((s) => s.topoDepth)) : 0;
    let maxPlanDepthRight = planAnchor;
    let lastPlanDepth = minPlanDepth;
    let currentDepthLeft = planAnchor;
    for (const st of planSteps) {
      const width = estimateHybridWidth(st, nowSec, MIN_PILL_PX);
      const relDepth = Math.max(0, Math.round(st.topoDepth - minPlanDepth));
      if (relDepth > lastPlanDepth) {
        currentDepthLeft = maxPlanDepthRight + GAP_PX;
        lastPlanDepth = relDepth;
      }
      let left = currentDepthLeft;
      // 同时尊重前驱节点（含已执行与已放置占位节点）的右边界
      for (const fk of st.fromStepKeys) {
        const pred = stepByKey.get(fk);
        if (pred && pred.layoutWidthPx > 0) {
          left = Math.max(left, pred.layoutLeftPx + pred.layoutWidthPx + GAP_PX);
        }
      }
      const prevLaneRight = laneLastRight.get(st.laneIndex);
      if (prevLaneRight !== undefined) {
        left = Math.max(left, prevLaneRight + GAP_PX);
      }
      st.layoutLeftPx = Math.round(left);
      st.layoutWidthPx = width;
      laneLastRight.set(st.laneIndex, st.layoutLeftPx + width);
      maxPlanDepthRight = Math.max(maxPlanDepthRight, st.layoutLeftPx + width);
    }

    // 生成时间刻度标尺
    const maxExecRight = execSteps.length > 0 ? playheadPx : LEFT_PAD + 200;
    const tickCount = Math.max(2, Math.min(8, Math.floor((maxExecRight - LEFT_PAD) / 96)));
    const tickMaxSec = Math.max(5, Math.ceil(nowSec));
    for (let i = 0; i <= tickCount; i++) {
      const ratio = i / tickCount;
      const x = Math.round(LEFT_PAD + ratio * Math.max(120, maxExecRight - LEFT_PAD));
      ticks.push({
        label: formatSecondsClock(ratio * tickMaxSec),
        leftPx: x,
      });
    }
  }

  const maxRightPx = steps.reduce((acc, s) => Math.max(acc, s.layoutLeftPx + s.layoutWidthPx), LEFT_PAD + 260);
  const canvasWidthPx = Math.max(360, maxRightPx + RIGHT_PAD);

  // 6. 计算汇总统计与当前活跃角色
  const mainEnabledSpecs = ir.nodes.filter((n) => n.enabled !== false);
  const totalSteps = progress?.total_nodes ?? mainEnabledSpecs.length;
  const completedSteps =
    progress?.completed_nodes ??
    mainEnabledSpecs.filter((n) => {
      const list = runsByNode.get(n.id);
      const last = list?.[list.length - 1];
      return Boolean(last && COMPLETED_NODE_STATUSES.has(last.status));
    }).length;
  const progressPct =
    progress?.progress_pct ??
    (totalSteps > 0 ? Math.min(100, Math.round((completedSteps * 100) / totalSteps)) : 0);

  const activeStep =
    execSteps.find((s) => ACTIVE_NODE_STATUSES.has(s.status)) ??
    execSteps[execSteps.length - 1] ??
    null;

  const totalHandoffs = handoffs.length;
  const completedHandoffs = handoffs.filter((h) => h.active).length;

  return {
    title,
    status,
    progressPct,
    elapsedMs,
    running,
    completedSteps,
    totalSteps,
    completedHandoffs,
    totalHandoffs,
    activeLaneId: activeStep?.laneId ?? null,
    activeStepLabel: activeStep?.label ?? null,
    lanes,
    steps,
    handoffs,
    ticks,
    playheadPx: Math.round(playheadPx),
    canvasWidthPx,
    axisMode,
  };
}
