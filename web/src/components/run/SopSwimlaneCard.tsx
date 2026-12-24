import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { I18nDict } from "../../i18n/translations";
import type { NodeRunRecord, WorkflowIr } from "../../types/flow";
import type { RunManagerOverview, RunProgressOverview } from "../../types/flowExt";
import { IconClock } from "../ui/Icons";
import {
  buildSwimlaneModel,
  formatCompactDuration,
  type SwimlaneAxisMode,
  type SwimlaneGlyph,
  type SwimlaneHandoff,
  type SwimlaneStep,
} from "./swimlaneModel";
import "./swimlane.css";

export interface SopSwimlaneCardProps {
  dict: I18nDict;
  title: string;
  status: string;
  ir: WorkflowIr;
  nodeRuns: NodeRunRecord[];
  progress?: RunProgressOverview | null;
  managerOverview?: RunManagerOverview | null;
  startedAt?: string | null;
  finishedAt?: string | null;
  selectedNodeId?: string | null;
  defaultExpanded?: boolean;
  onSelectNode?: (nodeId: string) => void;
  onOpenLogs?: () => void;
  onScrollToDetails?: () => void;
}

const AXIS_HEIGHT = 24;
const LANE_HEIGHT = 44;
const PILL_HEIGHT = 28;
const PILL_TOP_OFFSET = (LANE_HEIGHT - PILL_HEIGHT) / 2;
const TERMINAL_STATUSES = new Set(["succeeded", "failed", "cancelled", "queued"]);

const STATUS_DOT_COLOR: Record<string, string> = {
  succeeded: "var(--status-success)",
  running: "var(--status-running)",
  failed: "var(--status-danger)",
  waiting_approval: "var(--status-warning)",
  waiting_input: "var(--status-warning)",
  paused: "var(--status-warning)",
  cancelled: "var(--status-muted)",
  queued: "var(--status-muted)",
};

function LaneGlyphIcon({ glyph, color, size = 14 }: { glyph: SwimlaneGlyph; color: string; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill={color} aria-hidden="true" style={{ flexShrink: 0 }}>
      {glyph === "orchestrator" && (
        <>
          <circle cx="8" cy="3" r="1.6" />
          <circle cx="8" cy="13" r="1.6" />
          <circle cx="3" cy="8" r="1.6" />
          <circle cx="13" cy="8" r="1.6" />
          <circle cx="8" cy="8" r="1.4" opacity="0.55" />
        </>
      )}
      {glyph === "builder" && (
        <>
          <rect x="2.2" y="2.2" width="2.8" height="2.8" rx="0.6" />
          <rect x="6.6" y="2.2" width="2.8" height="2.8" rx="0.6" opacity="0.55" />
          <rect x="11" y="2.2" width="2.8" height="2.8" rx="0.6" />
          <rect x="2.2" y="6.6" width="2.8" height="2.8" rx="0.6" opacity="0.55" />
          <rect x="6.6" y="6.6" width="2.8" height="2.8" rx="0.6" />
          <rect x="11" y="6.6" width="2.8" height="2.8" rx="0.6" opacity="0.55" />
          <rect x="2.2" y="11" width="2.8" height="2.8" rx="0.6" />
          <rect x="6.6" y="11" width="2.8" height="2.8" rx="0.6" opacity="0.55" />
          <rect x="11" y="11" width="2.8" height="2.8" rx="0.6" />
        </>
      )}
      {glyph === "reviewer" && (
        <>
          <polygon points="8,13.4 5.2,9 10.8,9" />
          <polygon points="4.5,7 2,3 7,3" opacity="0.7" />
          <polygon points="11.5,7 9,3 14,3" opacity="0.7" />
        </>
      )}
      {glyph === "qa" && (
        <>
          <path d="M8 1.8l5 2.2v4c0 3.3-2.2 5.7-5 6.4-2.8-.7-5-3.1-5-6.4V4l5-2.2z" opacity="0.28" />
          <path d="M6 8.2l1.5 1.5L10.6 6" fill="none" stroke={color} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      )}
      {glyph === "approval" && <polygon points="8,2 14,8 8,14 2,8" />}
      {glyph === "subflow" && (
        <>
          <rect x="2" y="2.5" width="7" height="7" rx="1.5" opacity="0.45" />
          <rect x="7" y="6.5" width="7" height="7" rx="1.5" />
        </>
      )}
      {glyph === "task" && <polygon points="8,1.6 13.5,4.8 13.5,11.2 8,14.4 2.5,11.2 2.5,4.8" />}
    </svg>
  );
}

function buildConnectorPath(
  from: SwimlaneStep,
  to: SwimlaneStep,
  kind: SwimlaneHandoff["kind"],
): { d: string; sx: number; sy: number; tx: number; ty: number } {
  const sy = AXIS_HEIGHT + from.laneIndex * LANE_HEIGHT + LANE_HEIGHT / 2;
  const ty = AXIS_HEIGHT + to.laneIndex * LANE_HEIGHT + LANE_HEIGHT / 2;
  const fromRight = from.layoutLeftPx + from.layoutWidthPx;
  const toLeft = to.layoutLeftPx;

  if (kind === "reject_loop" && fromRight > toLeft + 4) {
    // 若发生同列或回跳返工，沿源胶囊右侧空白通道绕行避免穿过胶囊正文
    const sameColumn = Math.abs(from.layoutLeftPx - to.layoutLeftPx) < 40;
    if (sameColumn) {
      const gutterX = fromRight + 10;
      const toRight = to.layoutLeftPx + to.layoutWidthPx;
      return {
        d: `M ${fromRight} ${sy} L ${gutterX} ${sy} L ${gutterX} ${ty} L ${toRight} ${ty}`,
        sx: fromRight,
        sy,
        tx: toRight,
        ty,
      };
    }
    const sx = from.layoutLeftPx + from.layoutWidthPx / 2;
    const tx = to.layoutLeftPx + 10;
    const dropY = Math.max(sy, ty) + 21;
    return {
      d: `M ${sx} ${sy + 14} L ${sx} ${dropY} L ${tx} ${dropY} L ${tx} ${ty + 14}`,
      sx,
      sy: sy + 14,
      tx,
      ty: ty + 14,
    };
  }

  // 并发交叠：子步骤在父步骤结束前启动时从父步骤顶部/底部中段垂直分叉
  if (fromRight > toLeft - 4 && from.laneIndex !== to.laneIndex) {
    const sx = Math.max(from.layoutLeftPx + 12, Math.min(fromRight - 10, toLeft - 14));
    const exitY = ty > sy ? sy + 14 : sy - 14;
    const r = 5;
    const dy = ty - exitY;
    const dir = dy >= 0 ? 1 : -1;
    const tx = toLeft;
    if (Math.abs(tx - sx) >= r && Math.abs(dy) >= r) {
      return {
        d: `M ${sx} ${exitY} L ${sx} ${ty - dir * r} Q ${sx} ${ty} ${sx + r} ${ty} L ${tx} ${ty}`,
        sx,
        sy: exitY,
        tx,
        ty,
      };
    }
    return { d: `M ${sx} ${exitY} L ${sx} ${ty} L ${tx} ${ty}`, sx, sy: exitY, tx, ty };
  }

  const sx = fromRight;
  const tx = toLeft;
  if (Math.abs(sy - ty) < 2) {
    return { d: `M ${sx} ${sy} L ${tx} ${ty}`, sx, sy, tx, ty };
  }
  const midX = Math.round((sx + tx) / 2);
  const r = Math.min(6, Math.abs(midX - sx), Math.abs(ty - sy) / 2);
  const dir = ty > sy ? 1 : -1;
  return {
    d:
      `M ${sx} ${sy} ` +
      `L ${midX - r} ${sy} Q ${midX} ${sy} ${midX} ${sy + dir * r} ` +
      `L ${midX} ${ty - dir * r} Q ${midX} ${ty} ${midX + r} ${ty} ` +
      `L ${tx} ${ty}`,
    sx,
    sy,
    tx,
    ty,
  };
}

function pillFillPercent(step: SwimlaneStep): number {
  if (step.isPlannedPlaceholder) return 0;
  if (step.status === "succeeded" || step.status === "failed" || step.status === "skipped") return 100;
  if (step.status === "running") return 62;
  if (step.status === "waiting_approval" || step.status === "waiting_input" || step.status === "paused") return 48;
  return 0;
}

export function SopSwimlaneCard({
  dict,
  title,
  status,
  ir,
  nodeRuns,
  progress,
  managerOverview,
  startedAt,
  finishedAt,
  selectedNodeId,
  defaultExpanded = false,
  onSelectNode,
  onOpenLogs,
  onScrollToDetails,
}: SopSwimlaneCardProps) {
  const [expanded, setExpanded] = useState(defaultExpanded);
  const [axisMode, setAxisMode] = useState<SwimlaneAxisMode>("hybrid");
  const [menuOpen, setMenuOpen] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const toggleBtnRef = useRef<HTMLButtonElement | null>(null);
  const menuBtnRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const isLive = !TERMINAL_STATUSES.has(status);

  // 运行中时仅每秒推进一次逻辑时钟，避免高频 React 重渲染
  useEffect(() => {
    if (!isLive) return;
    let rafId = 0;
    let lastTick = performance.now();
    const loop = (now: number) => {
      if (now - lastTick >= 1000) {
        lastTick = now;
        setNowMs(Date.now());
      }
      rafId = requestAnimationFrame(loop);
    };
    rafId = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(rafId);
  }, [isLive]);

  // 点击菜单外部自动关闭
  useEffect(() => {
    if (!menuOpen) return;
    const onDocDown = (e: MouseEvent) => {
      if (
        menuRef.current &&
        !menuRef.current.contains(e.target as Node) &&
        menuBtnRef.current &&
        !menuBtnRef.current.contains(e.target as Node)
      ) {
        setMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocDown);
    return () => document.removeEventListener("mousedown", onDocDown);
  }, [menuOpen]);

  const model = useMemo(
    () =>
      buildSwimlaneModel({
        title,
        status,
        ir,
        nodeRuns,
        progress,
        managerOverview,
        startedAt,
        finishedAt,
        nowMs,
        axisMode,
      }),
    [title, status, ir, nodeRuns, progress, managerOverview, startedAt, finishedAt, nowMs, axisMode],
  );

  const stepByKey = useMemo(() => {
    const map = new Map<string, SwimlaneStep>();
    for (const s of model.steps) map.set(s.key, s);
    return map;
  }, [model.steps]);

  const laneById = useMemo(() => {
    const map = new Map(model.lanes.map((l) => [l.id, l]));
    return map;
  }, [model.lanes]);

  const activeLane = model.activeLaneId ? laneById.get(model.activeLaneId) ?? null : model.lanes[0] ?? null;
  const boardHeight = AXIS_HEIGHT + Math.max(1, model.lanes.length) * LANE_HEIGHT;

  // 展开运行中卡片时将时间游标平滑带入视野
  useEffect(() => {
    if (!expanded || !scrollRef.current || !isLive) return;
    const el = scrollRef.current;
    const targetLeft = Math.max(0, model.playheadPx - el.clientWidth * 0.65);
    if (Math.abs(el.scrollLeft - targetLeft) > 80) {
      el.scrollLeft = targetLeft;
    }
  }, [expanded, isLive, model.playheadPx]);

  function handleCardKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === "Escape") {
      if (menuOpen) {
        e.stopPropagation();
        setMenuOpen(false);
        menuBtnRef.current?.focus();
      } else if (expanded) {
        e.stopPropagation();
        setExpanded(false);
        toggleBtnRef.current?.focus();
      }
    }
  }

  function handleMenuKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    const items = Array.from(menuRef.current?.querySelectorAll("button") ?? []);
    if (items.length === 0) return;
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      items[(idx + 1) % items.length].focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      items[(idx - 1 + items.length) % items.length].focus();
    }
  }

  const toggleAriaLabel = [
    model.title,
    `${model.progressPct}%`,
    activeLane ? `${dict.swimlaneActiveRole}: ${activeLane.label}` : "",
    `${dict.swimlaneRuntime}: ${formatCompactDuration(model.elapsedMs)}`,
    `${dict.swimlaneSteps}: ${model.completedSteps}/${model.totalSteps}`,
    expanded ? dict.swimlaneCollapse : dict.swimlaneExpand,
  ]
    .filter(Boolean)
    .join(", ");

  const statusColor = STATUS_DOT_COLOR[model.status] ?? "var(--status-muted)";

  return (
    <section
      className={`zf-swimlane-card status-${model.status}${expanded ? " is-expanded" : ""}`}
      aria-label={model.title}
      onKeyDown={handleCardKeyDown}
    >
      {/* 头部：标题 + 渐变进度条 + 百分比 + 菜单 */}
      <div className="zf-swimlane-header-wrap">
        <button
          ref={toggleBtnRef}
          type="button"
          className="zf-swimlane-toggle"
          aria-expanded={expanded}
          aria-label={toggleAriaLabel}
          onClick={() => setExpanded((v) => !v)}
        >
          <span className="zf-swimlane-title-group">
            <span className={`zf-swimlane-app-icon status-${model.status}`}>
              <svg width="15" height="15" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
                <polygon points="8,1.5 13.8,4.9 13.8,11.1 8,14.5 2.2,11.1 2.2,4.9" />
                <circle cx="8" cy="8" r="1.9" fill="var(--bg-surface)" opacity="0.92" />
              </svg>
            </span>
            <span className="zf-swimlane-title">{model.title}</span>
          </span>

          <span className="zf-swimlane-progress-group">
            <span className="zf-swimlane-progress-track" aria-hidden="true">
              <span
                className={`zf-swimlane-progress-fill status-${model.status}`}
                style={{ width: `${Math.max(0, Math.min(100, model.progressPct))}%` }}
              />
            </span>
            <span className="zf-swimlane-pct">{model.progressPct}%</span>
          </span>
        </button>

        <div className="zf-swimlane-menu-wrap">
          <button
            ref={menuBtnRef}
            type="button"
            className="zf-swimlane-menu-btn"
            aria-label="More actions"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen((v) => !v)}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
              <circle cx="3.5" cy="8" r="1.3" />
              <circle cx="8" cy="8" r="1.3" />
              <circle cx="12.5" cy="8" r="1.3" />
            </svg>
          </button>

          {menuOpen && (
            <div
              ref={menuRef}
              className="zf-swimlane-menu"
              role="menu"
              onKeyDown={handleMenuKeyDown}
            >
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setExpanded((v) => !v);
                  setMenuOpen(false);
                }}
              >
                {expanded ? dict.swimlaneCollapse : dict.swimlaneExpand}
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setAxisMode((m) => (m === "hybrid" ? "equal" : "hybrid"));
                  setMenuOpen(false);
                }}
              >
                {axisMode === "hybrid" ? dict.swimlaneAxisEqual : dict.swimlaneAxisHybrid}
              </button>
              {onScrollToDetails && (
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    onScrollToDetails();
                    setMenuOpen(false);
                  }}
                >
                  {dict.swimlaneMenuDetails}
                </button>
              )}
              {onOpenLogs && (
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    onOpenLogs();
                    setMenuOpen(false);
                  }}
                >
                  {dict.swimlaneMenuLogs}
                </button>
              )}
            </div>
          )}
        </div>
      </div>

      {/* 折叠态第二行：当前活跃角色 + 实时耗时 + 重叠角色徽章叠层 */}
      {!expanded && (
        <div
          className="zf-swimlane-summary-row"
          onClick={() => setExpanded(true)}
          style={{ cursor: "pointer" }}
        >
          <span key={activeLane?.id ?? "none"} className="zf-swimlane-active-agent">
            {activeLane && (
              <LaneGlyphIcon glyph={activeLane.glyph} color={activeLane.color} size={15} />
            )}
            <span className="zf-swimlane-active-role">{activeLane?.label ?? model.status}</span>
            {model.activeStepLabel && (
              <span className="zf-swimlane-active-step">· {model.activeStepLabel}</span>
            )}
          </span>

          <span className="zf-swimlane-summary-right">
            <span className="zf-swimlane-runtime-chip">
              <span style={{ color: "var(--text-muted)", display: "inline-flex" }}>
                <IconClock size={13} />
              </span>
              {formatCompactDuration(model.elapsedMs)}
            </span>
            <span className="zf-swimlane-avatar-stack" aria-hidden="true">
              {model.lanes.slice(0, 5).map((lane) => (
                <span key={lane.id} className="zf-swimlane-avatar" title={lane.label}>
                  <LaneGlyphIcon glyph={lane.glyph} color={lane.color} size={12} />
                </span>
              ))}
              {model.lanes.length > 5 && (
                <span
                  className="zf-swimlane-avatar"
                  style={{ fontSize: "0.62rem", fontWeight: 700, color: "var(--text-muted)" }}
                >
                  +{model.lanes.length - 5}
                </span>
              )}
            </span>
          </span>
        </div>
      )}

      {/* 展开态：时间轴泳道画布 + 图例工具条 + 2×2 底栏 */}
      <div className="zf-swimlane-collapse" aria-hidden={!expanded}>
        <div className="zf-swimlane-collapse-inner">
          <div className="zf-swimlane-expanded-body">
            <div className="zf-swimlane-toolbar">
              <div className="zf-swimlane-legend">
                <span className="zf-swimlane-legend-item">
                  <span
                    className="zf-swimlane-swatch"
                    style={{ background: "var(--text-primary)" }}
                  />
                  {dict.swimlaneHandoffs}
                </span>
                <span className="zf-swimlane-legend-item">
                  <span
                    className="zf-swimlane-swatch"
                    style={{ borderTop: "2px dashed var(--status-warning)", height: 0 }}
                  />
                  {dict.swimlaneReworkEdge}
                </span>
                <span className="zf-swimlane-legend-item">
                  <span
                    className="zf-swimlane-swatch"
                    style={{ border: "1px dashed var(--border-strong)", background: "var(--bg-canvas)" }}
                  />
                  {dict.swimlanePlanned}
                </span>
              </div>

              <div style={{ display: "inline-flex", gap: 4 }}>
                <button
                  type="button"
                  className={`zf-btn ${axisMode === "hybrid" ? "zf-btn-primary" : ""}`}
                  style={{ padding: "0.14rem 0.45rem", fontSize: "0.69rem" }}
                  onClick={() => setAxisMode("hybrid")}
                >
                  {dict.swimlaneAxisHybrid}
                </button>
                <button
                  type="button"
                  className={`zf-btn ${axisMode === "equal" ? "zf-btn-primary" : ""}`}
                  style={{ padding: "0.14rem 0.45rem", fontSize: "0.69rem" }}
                  onClick={() => setAxisMode("equal")}
                >
                  {dict.swimlaneAxisEqual}
                </button>
              </div>
            </div>

            <div className="zf-swimlane-board">
              {/* 左侧固定角色图标列（可聚焦并弹出 Tooltip） */}
              <div className="zf-swimlane-icons-col">
                {model.lanes.map((lane) => (
                  <div key={lane.id} className="zf-swimlane-lane-icon-cell">
                    <button
                      type="button"
                      className={`zf-swimlane-lane-icon-btn${model.activeLaneId === lane.id ? " is-active-lane" : ""}`}
                      aria-label={lane.label}
                    >
                      <LaneGlyphIcon glyph={lane.glyph} color={lane.color} size={15} />
                    </button>
                    <span className="zf-swimlane-tooltip" role="tooltip">
                      {lane.label}
                    </span>
                  </div>
                ))}
              </div>

              {/* 右侧可横向滚动泳道时间画布 */}
              <div ref={scrollRef} className="zf-swimlane-scroll">
                <div
                  className="zf-swimlane-track"
                  style={{ width: model.canvasWidthPx, height: boardHeight }}
                >
                  {/* 顶部时间刻度 */}
                  <div className="zf-swimlane-axis">
                    {model.ticks.map((tk, idx) => {
                      const isFirst = idx === 0 && model.axisMode === "hybrid";
                      const isLast = idx === model.ticks.length - 1 && model.axisMode === "hybrid";
                      return (
                        <span
                          key={`${tk.label}-${idx}`}
                          className="zf-swimlane-tick"
                          style={{
                            left: tk.leftPx,
                            transform: isFirst
                              ? "translateX(0)"
                              : isLast
                                ? "translateX(-100%)"
                                : "translateX(-50%)",
                          }}
                        >
                          {tk.label}
                        </span>
                      );
                    })}
                  </div>

                  {/* 竖向刻度辅助线 */}
                  {model.ticks.map((tk, idx) => (
                    <span
                      key={`gl-${idx}`}
                      className="zf-swimlane-gridline"
                      style={{ left: tk.leftPx }}
                    />
                  ))}

                  {/* 泳道横带背景 */}
                  {model.lanes.map((lane, idx) => (
                    <div
                      key={`bg-${lane.id}`}
                      className="zf-swimlane-lane-bg"
                      style={{ top: AXIS_HEIGHT + idx * LANE_HEIGHT }}
                    />
                  ))}

                  {/* SVG 正交交接折线层 */}
                  <svg
                    className="zf-swimlane-svg"
                    width={model.canvasWidthPx}
                    height={boardHeight}
                    aria-hidden="true"
                  >
                    {model.handoffs.map((hf) => {
                      const from = stepByKey.get(hf.fromKey);
                      const to = stepByKey.get(hf.toKey);
                      if (!from || !to) return null;
                      const geom = buildConnectorPath(from, to, hf.kind);
                      const stroke =
                        hf.kind === "reject_loop"
                          ? "var(--status-warning)"
                          : hf.kind === "failure"
                            ? "var(--status-danger)"
                            : hf.active
                              ? "var(--text-primary)"
                              : "var(--border-strong)";
                      return (
                        <g key={hf.id} opacity={hf.active || hf.kind === "reject_loop" ? 0.92 : 0.65}>
                          <path
                            d={geom.d}
                            fill="none"
                            stroke={stroke}
                            strokeWidth={hf.active ? 1.6 : 1.25}
                            strokeDasharray={hf.kind === "reject_loop" ? "4 3" : undefined}
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          />
                          <circle cx={geom.sx} cy={geom.sy} r={2.2} fill={stroke} />
                          <circle cx={geom.tx} cy={geom.ty} r={2.2} fill={stroke} />
                        </g>
                      );
                    })}
                  </svg>

                  {/* 竖向当前游标线 */}
                  <div
                    className={`zf-swimlane-playhead${isLive ? " is-running" : ""}`}
                    style={{ left: model.playheadPx }}
                    aria-hidden="true"
                  />

                  {/* 各步骤胶囊条 */}
                  {model.steps.map((step) => {
                    const lane = laneById.get(step.laneId);
                    const accent = lane?.color ?? "var(--status-running)";
                    const fillPct = pillFillPercent(step);
                    const isSelected = Boolean(selectedNodeId && step.nodeId && selectedNodeId === step.nodeId);
                    const isWaiting =
                      step.status === "waiting_approval" ||
                      step.status === "waiting_input" ||
                      step.status === "paused";
                    const topPx = AXIS_HEIGHT + step.laneIndex * LANE_HEIGHT + PILL_TOP_OFFSET;
                    const durText = step.durationMs !== null ? formatCompactDuration(step.durationMs) : dict.swimlanePlanned;
                    const tooltipText = [
                      step.label,
                      lane?.label ? `(${lane.label})` : "",
                      step.attempt > 1 ? `#${step.attempt}` : "",
                      step.status,
                      durText,
                      step.activity ? `— ${step.activity}` : "",
                    ]
                      .filter(Boolean)
                      .join(" ");

                    return (
                      <button
                        key={step.key}
                        type="button"
                        title={tooltipText}
                        onClick={() => {
                          if (step.nodeId && onSelectNode) {
                            onSelectNode(step.nodeId);
                          }
                        }}
                        className={[
                          "zf-swimlane-pill",
                          step.isPlannedPlaceholder ? "is-planned" : "",
                          step.status === "running" ? "is-running" : "",
                          step.status === "failed" ? "is-failed" : "",
                          isWaiting ? "is-waiting" : "",
                          step.isManagerIntervention ? "is-manager" : "",
                          isSelected ? "is-selected" : "",
                        ]
                          .filter(Boolean)
                          .join(" ")}
                        style={{
                          left: step.layoutLeftPx,
                          top: topPx,
                          width: step.layoutWidthPx,
                          borderColor:
                            step.isPlannedPlaceholder || step.status === "failed" || isWaiting
                              ? undefined
                              : accent,
                        }}
                      >
                        {fillPct > 0 && (
                          <span
                            className="zf-swimlane-pill-fill"
                            style={{ width: `${fillPct}%`, background: accent }}
                            aria-hidden="true"
                          />
                        )}
                        <span className="zf-swimlane-pill-content">
                          {step.nodeKind === "approval" && <span className="zf-swimlane-diamond" aria-hidden="true" />}
                          {step.isManagerIntervention && (
                            <span
                              style={{
                                width: 6,
                                height: 6,
                                borderRadius: "999px",
                                background: accent,
                                flexShrink: 0,
                              }}
                              aria-hidden="true"
                            />
                          )}
                          <span className="zf-swimlane-pill-label">{step.label}</span>
                          {step.attempt > 1 && !step.isManagerIntervention && (
                            <span className="zf-swimlane-pill-chip">#{step.attempt}</span>
                          )}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            {/* 2×2 底栏元数据网格 */}
            <div className="zf-swimlane-footer">
              <div className="zf-swimlane-meta-item">
                <span className="zf-swimlane-meta-icon zf-swimlane-status-dot" style={{ background: statusColor }} />
                <span>{dict.swimlaneStatus}:</span>
                <strong>{model.status}</strong>
              </div>
              <div className="zf-swimlane-meta-item">
                <span className="zf-swimlane-meta-icon" style={{ color: "var(--text-muted)", display: "inline-flex" }}>
                  <IconClock size={13} />
                </span>
                <span>{dict.swimlaneRuntime}:</span>
                <strong>{formatCompactDuration(model.elapsedMs)}</strong>
              </div>
              <div className="zf-swimlane-meta-item">
                <span className="zf-swimlane-meta-icon" style={{ display: "inline-flex", color: "var(--text-muted)" }}>
                  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
                    <path d="M2 5h10M9 2l3 3-3 3M14 11H4M7 8l-3 3 3 3" strokeLinecap="round" strokeLinejoin="round" />
                  </svg>
                </span>
                <span>{dict.swimlaneHandoffs}:</span>
                <strong>
                  {model.completedHandoffs}/{model.totalHandoffs}
                </strong>
              </div>
              <div className="zf-swimlane-meta-item">
                <span className="zf-swimlane-meta-icon" style={{ display: "inline-flex", color: "var(--text-muted)" }}>
                  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
                    <path d="M2.5 8.5l3 3 8-8" strokeLinecap="round" strokeLinejoin="round" />
                  </svg>
                </span>
                <span>{dict.swimlaneSteps}:</span>
                <strong>
                  {model.completedSteps}/{model.totalSteps}
                </strong>
              </div>
            </div>
          </div>
        </div>
      </div>

      {/* 屏幕阅读器语义摘要列表 */}
      <ul className="zf-sr-only">
        {model.lanes.map((lane) => {
          const laneSteps = model.steps.filter((s) => s.laneId === lane.id);
          return (
            <li key={`sr-${lane.id}`}>
              {lane.label}:{" "}
              {laneSteps
                .map(
                  (s) =>
                    `${s.label} (${s.status}${s.fromStepKeys.length > 0 ? `, from ${s.fromStepKeys.join(", ")}` : ""})`,
                )
                .join("; ")}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
