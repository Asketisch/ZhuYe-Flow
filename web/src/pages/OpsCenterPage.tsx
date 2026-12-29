import { useEffect, useMemo, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { ClaimFunnelCard } from "../components/ops/ClaimFunnelCard";
import { McpEventsPanel } from "../components/ops/McpEventsPanel";
import { ScheduleGuardModal } from "../components/ops/ScheduleGuardModal";
import { DiffViewer } from "../components/ui/DiffViewer";
import { IconCheck, IconClock, IconCopy, IconPlay, IconPlus, IconTrash } from "../components/ui/Icons";
import { RichMarkdown } from "../components/ui/RichMarkdown";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import { parseNaturalSchedule } from "../utils/cronNaturalParser";
import type { WorkflowRecord } from "../types/flow";
import type {
  EvolutionFindingItem,
  EvolutionProposalItem,
  NotificationBotItem,
  NotificationDeliveryItem,
  RoomMessageItem,
  RunnerItem,
  RunnerTaskItem,
  ScheduleExecutionItem,
  ScheduleExtItem,
  TeamRoomItem,
} from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
}

export function OpsCenterPage({ dict, activeProjectId, workflows }: Props) {
  const ui = useUiFeedback();
  const [tab, setTab] = useState<"runners" | "bots" | "schedules" | "mcp_events" | "evolution">("runners");
  const [guardSchedule, setGuardSchedule] = useState<ScheduleExtItem | null>(null);

  // Runners
  const [runners, setRunners] = useState<RunnerItem[]>([]);
  const [bindCode, setBindCode] = useState<string | null>(null);
  const [selectedRunnerId, setSelectedRunnerId] = useState<string | null>(null);
  const [runnerTasks, setRunnerTasks] = useState<RunnerTaskItem[]>([]);

  // Bots & Rooms
  const [bots, setBots] = useState<NotificationBotItem[]>([]);
  const [deliveries, setDeliveries] = useState<NotificationDeliveryItem[]>([]);
  const [rooms, setRooms] = useState<TeamRoomItem[]>([]);
  const [activeRoomId, setActiveRoomId] = useState<string | null>(null);
  const [roomMsgs, setRoomMsgs] = useState<RoomMessageItem[]>([]);
  const [botName, setBotName] = useState("");
  const [botChannel, setBotChannel] = useState("feishu");
  const [botUrl, setBotUrl] = useState("");
  const [botSecret, setBotSecret] = useState("");
  const [botTemplate, setBotTemplate] = useState("[ZhuYe-Flow] {{ workflow }} ({{ status }}): {{ summary }}");
  const [roomTitle, setRoomTitle] = useState("");
  const [roomInput, setRoomInput] = useState("");

  // Schedules Ext & Shared Market
  const [extSchedules, setExtSchedules] = useState<ScheduleExtItem[]>([]);
  const [selectedSchedId, setSelectedSchedId] = useState<string | null>(null);
  const [schedExecs, setSchedExecs] = useState<ScheduleExecutionItem[]>([]);
  const [sharedDb, setSharedDb] = useState<
    Array<{
      id: string;
      slug: string;
      name: string;
      description: string;
      cron_expr: string;
      task_mode: string;
      prompt_template: string;
      install_count: number;
      latest_version: number;
    }>
  >([]);
  const [sharedBuiltins, setSharedBuiltins] = useState<
    Array<{ slug: string; name: string; description: string; cron_expr: string; task_mode: string; prompt_template: string }>
  >([]);
  const [schedName, setSchedName] = useState("");
  const [schedCron, setSchedCron] = useState("0 9 * * *");
  const [schedNatural, setSchedNatural] = useState("");
  const [schedCleanAck, setSchedCleanAck] = useState(false);
  const [schedMode, setSchedMode] = useState("ai_prompt");
  const [schedWfId, setSchedWfId] = useState("");
  const [schedPrompt, setSchedPrompt] = useState("总结昨日运行成功率与阻塞需求");
  const [cronPreview, setCronPreview] = useState<string[]>([]);
  const [pubSlug, setPubSlug] = useState("");
  const [pubDesc, setPubDesc] = useState("");

  // Evolution
  const [findings, setFindings] = useState<EvolutionFindingItem[]>([]);
  const [proposals, setProposals] = useState<EvolutionProposalItem[]>([]);
  const [findingSeverityFilter, setFindingSeverityFilter] = useState("");
  const [findingTitle, setFindingTitle] = useState("");
  const [findingSeverity, setFindingSeverity] = useState("warning");
  const [propAssetKind, setPropAssetKind] = useState("verification_gate");
  const [propLevel, setPropLevel] = useState(1);
  const [propAnchored, setPropAnchored] = useState(false);
  const [propRationale, setPropRationale] = useState("");
  const [propPatch, setPropPatch] = useState("- 要求生成变更前先执行全量编译检查");
  const [canaryPctMap, setCanaryPctMap] = useState<Record<string, number>>({});

  const originUrl =
    typeof window !== "undefined" && window.location?.origin
      ? window.location.origin
      : "http://localhost:8090";

  async function loadAll() {
    try {
      const [rRes, bRes, dRes, sRes] = await Promise.all([
        flowExtApi.listRunners(activeProjectId || undefined),
        flowExtApi.listBots(activeProjectId || undefined),
        flowExtApi.listDeliveries(),
        flowExtApi.listSharedSchedules(),
      ]);
      setRunners(rRes.items);
      setBots(bRes.items);
      setDeliveries(dRes.items);
      setSharedDb(sRes.items || []);
      setSharedBuiltins(sRes.builtins || []);
      if (activeProjectId) {
        const [rmRes, fRes, pRes, exSch] = await Promise.all([
          flowExtApi.listRooms(activeProjectId),
          flowExtApi.listEvolutionFindings(activeProjectId),
          flowExtApi.listEvolutionProposals(activeProjectId),
          flowExtApi.listSchedulesExt(activeProjectId).catch(() => ({ items: [] })),
        ]);
        setRooms(rmRes.items);
        setFindings(fRes.items);
        setProposals(pRes.items);
        setExtSchedules(exSch.items || []);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  useEffect(() => {
    if (!selectedRunnerId) {
      setRunnerTasks([]);
      return;
    }
    void flowExtApi.listRunnerTasks(selectedRunnerId).then((r) => setRunnerTasks(r.items)).catch(() => {});
  }, [selectedRunnerId]);

  useEffect(() => {
    if (!selectedSchedId) {
      setSchedExecs([]);
      return;
    }
    void flowExtApi.listScheduleExecutions(selectedSchedId).then((r) => setSchedExecs(r.items)).catch(() => {});
  }, [selectedSchedId]);

  useEffect(() => {
    if (!activeRoomId) {
      setRoomMsgs([]);
      return;
    }
    const fetchMsgs = () => {
      void flowExtApi.listRoomMessages(activeRoomId).then((r) => setRoomMsgs(r.items)).catch(() => {});
    };
    fetchMsgs();
    const t = window.setInterval(() => {
      if (document.visibilityState === "visible") fetchMsgs();
    }, 6000);
    return () => window.clearInterval(t);
  }, [activeRoomId]);

  const filteredFindings = useMemo(() => {
    return findings.filter((f) => !findingSeverityFilter || f.severity === findingSeverityFilter);
  }, [findings, findingSeverityFilter]);

  function copyText(text: string) {
    navigator.clipboard?.writeText(text).catch(() => {});
    ui.success("已复制到剪贴板");
  }

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
        <button className={`zf-btn ${tab === "runners" ? "zf-btn-primary" : ""}`} onClick={() => setTab("runners")}>
          远程执行机 Runners ({runners.length})
        </button>
        <button className={`zf-btn ${tab === "bots" ? "zf-btn-primary" : ""}`} onClick={() => setTab("bots")}>
          通知机器人 & 协作室 ({bots.length})
        </button>
        <button className={`zf-btn ${tab === "schedules" ? "zf-btn-primary" : ""}`} onClick={() => setTab("schedules")}>
          AI 定时调度 ({extSchedules.length})
        </button>
        <button className={`zf-btn ${tab === "mcp_events" ? "zf-btn-primary" : ""}`} onClick={() => setTab("mcp_events")}>
          {dict.mcpEventsTab}
        </button>
        <button className={`zf-btn ${tab === "evolution" ? "zf-btn-primary" : ""}`} onClick={() => setTab("evolution")}>
          RSI 自我进化 ({proposals.length})
        </button>
      </div>

      {/* 1. RUNNERS */}
      {tab === "runners" && (
        <div style={{ display: "grid", gap: "0.85rem" }}>
          <ClaimFunnelCard projectId={activeProjectId} />
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
              <strong>注册本机或私有节点为远程 Runner（免上传本地模型密钥）</strong>
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  void flowExtApi
                    .createRunnerBindCode(activeProjectId, "my-workstation")
                    .then((r) => {
                      setBindCode(r.bind_code);
                      ui.success("绑定码已生成（30 分钟内有效）");
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                生成一次性绑定码
              </button>
            </div>
            {bindCode && (
              <div style={{ position: "relative" }}>
                <pre style={{ margin: 0, padding: "0.65rem", background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.8rem", fontFamily: "var(--font-mono)" }}>
                  {`zhuye-flow runner --url ${originUrl} --bind-code ${bindCode} --name dev-runner`}
                </pre>
                <button
                  className="zf-btn"
                  style={{ position: "absolute", top: 6, right: 6, padding: "0.18rem 0.5rem", fontSize: 11 }}
                  onClick={() => copyText(`zhuye-flow runner --url ${originUrl} --bind-code ${bindCode} --name dev-runner`)}
                >
                  <IconCopy size={12} /> 复制
                </button>
              </div>
            )}
          </div>

          <div style={{ display: "grid", gridTemplateColumns: selectedRunnerId ? "1.3fr 1fr" : "1fr", gap: "0.85rem" }}>
            <div style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
              {runners.map((rn) => (
                <div key={rn.id} className="zf-card" style={{ padding: "0.85rem", display: "grid", gap: 6 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                    <div>
                      <strong>{rn.name}</strong> <span className="zf-badge">{rn.status}</span>{" "}
                      <span className="zf-badge">{rn.hostname} / {rn.os_arch}</span>{" "}
                      <span className="zf-badge">负载 {rn.active_runs}/{rn.run_limit}</span>
                    </div>
                    <div style={{ display: "flex", gap: "0.4rem", alignItems: "center", flexWrap: "wrap" }}>
                      <input
                        className="zf-input"
                        type="number"
                        min={1}
                        max={32}
                        style={{ width: 65 }}
                        title="并发上限 run_limit"
                        defaultValue={rn.run_limit}
                        onBlur={(e) => {
                          const v = Number(e.target.value);
                          if (v > 0 && v !== rn.run_limit) {
                            void flowExtApi.updateRunner(rn.id, { run_limit: v }).then(loadAll).catch((err) => ui.error(String(err)));
                          }
                        }}
                      />
                      <button
                        className="zf-btn"
                        onClick={() =>
                          void flowExtApi
                            .updateRunner(rn.id, { status: rn.status === "drained" ? "online" : "drained" })
                            .then(loadAll)
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        {rn.status === "drained" ? "恢复调度" : "排空 Drain"}
                      </button>
                      <button
                        className="zf-btn"
                        onClick={() =>
                          void flowExtApi
                            .updateRunner(rn.id, { allow_privileged_sandbox: !rn.allow_privileged_sandbox })
                            .then(loadAll)
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        {rn.allow_privileged_sandbox ? "关闭特权沙箱" : "开启特权沙箱"}
                      </button>
                      <button
                        className={`zf-btn ${selectedRunnerId === rn.id ? "zf-btn-primary" : ""}`}
                        onClick={() => setSelectedRunnerId(selectedRunnerId === rn.id ? null : rn.id)}
                      >
                        任务队列
                      </button>
                      <button
                        className="zf-btn zf-btn-danger"
                        onClick={() =>
                          void flowExtApi
                            .deleteRunner(rn.id)
                            .then(() => {
                              if (selectedRunnerId === rn.id) setSelectedRunnerId(null);
                              return loadAll();
                            })
                            .catch((e) => ui.error(String(e)))
                        }
                      >
                        <IconTrash size={12} />
                      </button>
                    </div>
                  </div>
                  {rn.runtimes_json && rn.runtimes_json.length > 0 && (
                    <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                      {rn.runtimes_json.map((rt, i) => (
                        <span
                          key={i}
                          className="zf-badge"
                          style={{
                            fontSize: "0.7rem",
                            color: rt.available ? "var(--status-success)" : "var(--text-muted)",
                          }}
                        >
                          {rt.executor_id} {rt.available ? "✓" : "×"}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              ))}
            </div>

            {selectedRunnerId && (
              <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong>节点任务队列 ({runnerTasks.length})</strong>
                  <button
                    className="zf-btn zf-btn-primary"
                    style={{ fontSize: "0.75rem" }}
                    onClick={() =>
                      void flowExtApi
                        .enqueueRunnerTask(selectedRunnerId, "health_check", { reason: "manual_ui" })
                        .then(() => flowExtApi.listRunnerTasks(selectedRunnerId).then((r) => setRunnerTasks(r.items)))
                        .then(() => ui.success("已下发健康检查任务"))
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    + 下发探活任务
                  </button>
                </div>
                {runnerTasks.length === 0 ? (
                  <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>队列空闲</div>
                ) : (
                  runnerTasks.map((t) => (
                    <div key={t.id} style={{ padding: "0.45rem", borderRadius: 6, background: "var(--bg-subtle)", fontSize: "0.78rem" }}>
                      <div style={{ display: "flex", justifyContent: "space-between" }}>
                        <strong>{t.action || t.kind || "-"}</strong>
                        <span className="zf-badge">{t.status}</span>
                      </div>
                      {t.error && (
                        <div style={{ fontSize: "0.72rem", color: "var(--status-danger)", marginTop: 2 }}>
                          {t.error}
                        </div>
                      )}
                      <div style={{ fontSize: "0.72rem", color: "var(--text-muted)", marginTop: 2 }}>
                        {new Date(t.created_at).toLocaleString()}
                      </div>
                    </div>
                  ))
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {/* 2. BOTS & TEAM ROOMS */}
      {tab === "bots" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.9rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>通知机器人通道 (企微 / 飞书 / 钉钉 / Webhook)</h4>
            <div style={{ display: "grid", gridTemplateColumns: "110px 1fr 1fr", gap: "0.45rem" }}>
              <select className="zf-select" value={botChannel} onChange={(e) => setBotChannel(e.target.value)}>
                <option value="feishu">飞书</option>
                <option value="wecom">企业微信</option>
                <option value="dingtalk">钉钉</option>
                <option value="webhook">Webhook</option>
              </select>
              <input className="zf-input" placeholder="名称" value={botName} onChange={(e) => setBotName(e.target.value)} />
              <input className="zf-input" type="password" placeholder="HMAC 签名密钥 (可选)" value={botSecret} onChange={(e) => setBotSecret(e.target.value)} />
            </div>
            <input className="zf-input" placeholder="Webhook URL (https://...)" value={botUrl} onChange={(e) => setBotUrl(e.target.value)} />
            <div style={{ display: "flex", gap: 6 }}>
              <input className="zf-input" placeholder="消息模板" value={botTemplate} onChange={(e) => setBotTemplate(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  botName.trim() &&
                  botUrl.trim() &&
                  void flowExtApi
                    .createBot({
                      project_id: activeProjectId,
                      scope: activeProjectId ? "project" : "platform",
                      channel: botChannel,
                      name: botName.trim(),
                      webhook_url: botUrl.trim(),
                      secret: botSecret.trim() || undefined,
                      message_template: botTemplate,
                    })
                    .then(() => {
                      setBotName("");
                      setBotUrl("");
                      setBotSecret("");
                      ui.success("通知机器人已保存");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                添加通道
              </button>
            </div>
            {bots.map((b) => (
              <div key={b.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.35rem 0" }}>
                <span>
                  <strong>{b.name}</strong> <span className="zf-badge">{b.channel}</span>{" "}
                  <span className="zf-badge">{b.enabled ? "启用" : "停用"}</span>
                </span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button className="zf-btn" onClick={() => void flowExtApi.toggleBot(b.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                    {b.enabled ? "停用" : "启用"}
                  </button>
                  <button className="zf-btn" onClick={() => void flowExtApi.testBot(b.id).then(loadAll).then(() => ui.info("已发送测试推送")).catch((e) => ui.error(String(e)))}>
                    测试
                  </button>
                  <button className="zf-btn zf-btn-danger" onClick={() => void flowExtApi.deleteBot(b.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
            <div style={{ marginTop: 6, fontSize: "0.78rem", color: "var(--text-muted)" }}>
              最近投递记录 ({deliveries.length})：
              {deliveries.slice(0, 5).map((d) => (
                <div key={d.id}>
                  [{d.status} {d.response_code ?? ""}] {d.event_type} · {new Date(d.created_at).toLocaleTimeString()}
                </div>
              ))}
            </div>
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>团队多人实时协作室</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="协作室名称..." value={roomTitle} onChange={(e) => setRoomTitle(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId}
                onClick={() =>
                  activeProjectId &&
                  roomTitle.trim() &&
                  void flowExtApi
                    .createRoom(activeProjectId, roomTitle.trim())
                    .then((rm) => {
                      setRoomTitle("");
                      setActiveRoomId(rm.id);
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                <IconPlus size={13} /> 创建
              </button>
            </div>
            <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
              {rooms.map((rm) => (
                <div key={rm.id} style={{ display: "inline-flex", gap: 2 }}>
                  <button className={`zf-btn ${activeRoomId === rm.id ? "zf-btn-primary" : ""}`} onClick={() => setActiveRoomId(rm.id)}>
                    # {rm.title}
                  </button>
                  {activeProjectId && (
                    <button
                      className="zf-btn zf-btn-danger"
                      style={{ padding: "0.2rem 0.45rem" }}
                      onClick={() =>
                        void flowExtApi
                          .deleteRoom(activeProjectId, rm.id)
                          .then(() => {
                            if (activeRoomId === rm.id) setActiveRoomId(null);
                            return loadAll();
                          })
                          .catch((e) => ui.error(String(e)))
                      }
                    >
                      ×
                    </button>
                  )}
                </div>
              ))}
            </div>
            <div style={{ maxHeight: 230, overflowY: "auto", background: "var(--bg-subtle)", borderRadius: 6, padding: "0.55rem", display: "grid", gap: 6 }}>
              {roomMsgs.map((m) => (
                <div key={m.id} style={{ fontSize: "0.8rem" }}>
                  <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                    [{m.sender_type}] · {new Date(m.created_at).toLocaleTimeString()}
                  </div>
                  <RichMarkdown text={m.content} />
                </div>
              ))}
              {roomMsgs.length === 0 && <span style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>选择或新建协作室后开始协同讨论。</span>}
            </div>
            {activeRoomId && (
              <div style={{ display: "flex", gap: "0.4rem" }}>
                <input
                  className="zf-input"
                  placeholder="发送消息 (@mention / Markdown)..."
                  value={roomInput}
                  onChange={(e) => setRoomInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && roomInput.trim()) {
                      void flowExtApi
                        .postRoomMessage(activeRoomId, roomInput.trim())
                        .then((m) => {
                          setRoomInput("");
                          setRoomMsgs((p) => [...p, m]);
                        })
                        .catch((err) => ui.error(String(err)));
                    }
                  }}
                />
                <button
                  className="zf-btn zf-btn-primary"
                  onClick={() =>
                    roomInput.trim() &&
                    void flowExtApi
                      .postRoomMessage(activeRoomId, roomInput.trim())
                      .then((m) => {
                        setRoomInput("");
                        setRoomMsgs((p) => [...p, m]);
                      })
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  发送
                </button>
              </div>
            )}
          </div>
        </div>
      )}

      {/* 3. EXTENDED SCHEDULES & SHARED MARKET */}
      {tab === "schedules" && (
        <div style={{ display: "grid", gap: "0.9rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.9rem" }}>
            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
              <h4 style={{ margin: 0 }}>新建 AI 定时任务 / 自动触发器</h4>
              <input className="zf-input" placeholder="任务名称..." value={schedName} onChange={(e) => setSchedName(e.target.value)} />
              <input
                className="zf-input"
                placeholder="一句话描述，如：每个工作日 09:30 / 每 2 小时 / 每天 22:00"
                value={schedNatural}
                onChange={(e) => {
                  const val = e.target.value;
                  setSchedNatural(val);
                  const parsed = parseNaturalSchedule(val);
                  if (parsed) setSchedCron(parsed.cron);
                }}
              />
              {schedNatural.trim() && (() => {
                const parsed = parseNaturalSchedule(schedNatural);
                return parsed ? (
                  <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                    已解析: <strong>{parsed.summary}</strong> → <code>{parsed.cron}</code>
                  </div>
                ) : null;
              })()}
              <div style={{ display: "flex", gap: "0.4rem" }}>
                <input className="zf-input" placeholder="Cron (如 0 9 * * 1-5)" value={schedCron} onChange={(e) => setSchedCron(e.target.value)} />
                <button
                  className="zf-btn"
                  onClick={() =>
                    void flowExtApi
                      .previewCron(schedCron)
                      .then((r) => setCronPreview(r.next_occurrences))
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  预览触发时间
                </button>
              </div>
              <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.72rem", color: "var(--text-muted)" }}>
                <input type="checkbox" checked={schedCleanAck} onChange={(e) => setSchedCleanAck(e.target.checked)} />
                建议先观察最近 2 次手动运行均干净通过，再启用无人值守定时任务。
              </label>
              {cronPreview.length > 0 && (
                <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", background: "var(--bg-subtle)", padding: 6, borderRadius: 6 }}>
                  {cronPreview.map((t, i) => <div key={i}>#{i + 1}: {new Date(t).toLocaleString()}</div>)}
                </div>
              )}
              <div style={{ display: "grid", gridTemplateColumns: "145px 1fr", gap: 6 }}>
                <select className="zf-select" value={schedMode} onChange={(e) => setSchedMode(e.target.value)}>
                  <option value="ai_prompt">AI Prompt 任务</option>
                  <option value="workflow">工作流 DAG</option>
                </select>
                <select className="zf-select" value={schedWfId} onChange={(e) => setSchedWfId(e.target.value)}>
                  <option value="">默认项目工作流</option>
                  {workflows.map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}
                </select>
              </div>
              <textarea className="zf-textarea" rows={3} placeholder="AI 提示词模板..." value={schedPrompt} onChange={(e) => setSchedPrompt(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId}
                onClick={() =>
                  activeProjectId &&
                  schedName.trim() &&
                  void flowExtApi
                    .createExtSchedule(activeProjectId, {
                      name: schedName.trim(),
                      cron_expr: schedCron.trim(),
                      task_mode: schedMode,
                      prompt_template: schedPrompt,
                      workflow_id: schedWfId || undefined,
                    })
                    .then(() => {
                      setSchedName("");
                      ui.success("已创建 AI 定时任务");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                保存定时任务
              </button>
            </div>

            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
              <h4 style={{ margin: 0 }}>共享定时任务市场 ({sharedDb.length + sharedBuiltins.length})</h4>
              <div style={{ display: "grid", gap: 6, padding: "0.55rem", borderRadius: 6, background: "var(--bg-subtle)" }}>
                <div style={{ fontSize: "0.78rem", fontWeight: 600 }}>发布当前模板至共享市场：</div>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1.4fr auto", gap: 4 }}>
                  <input className="zf-input" placeholder="slug (如 daily-qa)" value={pubSlug} onChange={(e) => setPubSlug(e.target.value)} />
                  <input className="zf-input" placeholder="模板说明" value={pubDesc} onChange={(e) => setPubDesc(e.target.value)} />
                  <button
                    className="zf-btn"
                    onClick={() =>
                      pubSlug.trim() &&
                      void flowExtApi
                        .publishSharedSchedule({
                          slug: pubSlug.trim(),
                          name: schedName.trim() || pubSlug.trim(),
                          description: pubDesc.trim(),
                          cron_expr: schedCron.trim(),
                          task_mode: schedMode,
                          prompt_template: schedPrompt,
                        })
                        .then(() => {
                          setPubSlug("");
                          setPubDesc("");
                          ui.success("已发布到共享定时任务市场");
                          return loadAll();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    发布
                  </button>
                </div>
              </div>
              {sharedDb.map((s) => (
                <div key={s.id} style={{ padding: "0.55rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                  <div>
                    <strong style={{ fontSize: "0.84rem" }}>{s.name}</strong> <span className="zf-badge">v{s.latest_version} · ↓{s.install_count}</span>
                    <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>{s.description} · <code>{s.cron_expr}</code></div>
                  </div>
                  <button
                    className="zf-btn zf-btn-primary"
                    disabled={!activeProjectId}
                    onClick={() =>
                      activeProjectId &&
                      void flowExtApi
                        .installSharedSchedule(s.id, { project_id: activeProjectId })
                        .then(() => {
                          ui.success(`已安装「${s.name}」`);
                          return loadAll();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    安装
                  </button>
                </div>
              ))}
              {sharedBuiltins.map((s) => (
                <div key={s.slug} style={{ padding: "0.55rem", borderRadius: 6, border: "1px solid var(--border-subtle)", display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                  <div>
                    <strong style={{ fontSize: "0.84rem" }}>{s.name}</strong> <span className="zf-badge">官方内置</span>
                    <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>{s.description} · <code>{s.cron_expr}</code></div>
                  </div>
                  <button
                    className="zf-btn"
                    disabled={!activeProjectId}
                    onClick={() =>
                      activeProjectId &&
                      void flowExtApi
                        .createExtSchedule(activeProjectId, {
                          name: s.name,
                          cron_expr: s.cron_expr,
                          task_mode: s.task_mode,
                          prompt_template: s.prompt_template,
                        })
                        .then(() => {
                          ui.success(`已安装「${s.name}」`);
                          return loadAll();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    安装
                  </button>
                </div>
              ))}
            </div>
          </div>

          {/* 已有定时任务管理清单 + 执行历史 */}
          <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <strong>项目扩展定时任务列表 ({extSchedules.length})</strong>
            {extSchedules.map((sc) => (
              <div key={sc.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", borderBottom: "1px solid var(--border-subtle)", padding: "0.45rem 0", flexWrap: "wrap", gap: 8 }}>
                <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 6 }}>
                  <strong>{sc.name}</strong> <code style={{ fontFamily: "var(--font-mono)" }}>{sc.cron_expr}</code>
                  <span className="zf-badge">{sc.task_mode}</span>
                  <span className="zf-badge">{sc.enabled ? "启用" : "停用"}</span>
                  {sc.ended_at && (
                    <span className="zf-badge" style={{ color: "var(--status-failed)", borderColor: "var(--status-failed)" }}>
                      {dict.schedEndedBadge}: {sc.end_reason || "ended"}
                    </span>
                  )}
                  {(sc.failure_streak ?? 0) > 0 && (
                    <span className="zf-badge" style={{ color: "var(--status-warning)", borderColor: "var(--status-warning)" }}>
                      {dict.schedStreakBadge}: {sc.failure_streak}
                    </span>
                  )}
                  {sc.backoff_until && (
                    <span className="zf-badge">
                      {dict.schedBackoffBadge}: {new Date(sc.backoff_until).toLocaleString()}
                    </span>
                  )}
                  {sc.check_script && (
                    <span className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>
                      check:{sc.check_script}
                    </span>
                  )}
                  {sc.ends_at && !sc.ended_at && (
                    <span style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>
                      ends_at: {new Date(sc.ends_at).toLocaleString()}
                    </span>
                  )}
                  {sc.next_run_at && (
                    <span style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
                      下次: {new Date(sc.next_run_at).toLocaleString()}
                    </span>
                  )}
                </div>
                <div style={{ display: "flex", gap: 4 }}>
                  {activeProjectId && (
                    <>
                      <button className="zf-btn zf-btn-primary" style={{ fontSize: "0.75rem" }} onClick={() => void flowExtApi.runScheduleExtNow(activeProjectId, sc.id).then(() => { setSelectedSchedId(sc.id); ui.success("已立即执行"); return loadAll(); }).catch((e) => ui.error(String(e)))}>
                        <IconPlay size={12} /> 立即执行
                      </button>
                      <button className="zf-btn" style={{ fontSize: "0.75rem" }} onClick={() => setGuardSchedule(sc)}>
                        {dict.schedGuardBtn}
                      </button>
                      <button className="zf-btn" style={{ fontSize: "0.75rem" }} onClick={() => void flowApi.toggleSchedule(activeProjectId, sc.id, !sc.enabled).then(loadAll).catch((e) => ui.error(String(e)))}>
                        {sc.enabled ? "停用" : "启用"}
                      </button>
                      <button className={`zf-btn ${selectedSchedId === sc.id ? "zf-btn-primary" : ""}`} style={{ fontSize: "0.75rem" }} onClick={() => setSelectedSchedId(selectedSchedId === sc.id ? null : sc.id)}>
                        <IconClock size={12} /> 执行历史
                      </button>
                      <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.75rem" }} onClick={() => void flowApi.deleteSchedule(activeProjectId, sc.id).then(loadAll).catch((e) => ui.error(String(e)))}>
                        <IconTrash size={12} />
                      </button>
                    </>
                  )}
                </div>
              </div>
            ))}

            {selectedSchedId && (
              <div style={{ padding: 10, borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: 6 }}>
                <strong style={{ fontSize: "0.82rem" }}>调度执行轨迹 ({schedExecs.length})</strong>
                {schedExecs.length === 0 ? (
                  <span style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>尚无执行记录</span>
                ) : (
                  schedExecs.map((ex) => (
                    <div key={ex.id} style={{ borderBottom: "1px solid var(--border-subtle)", paddingBottom: 4, fontSize: "0.78rem" }}>
                      <div>
                        <span className="zf-badge">{ex.status}</span> <strong>{ex.summary}</strong>{" "}
                        <span style={{ color: "var(--text-muted)" }}>{new Date(ex.started_at).toLocaleString()}</span>
                      </div>
                      {ex.output_text && <pre style={{ margin: "4px 0 0", whiteSpace: "pre-wrap", color: "var(--text-muted)" }}>{ex.output_text}</pre>}
                    </div>
                  ))
                )}
              </div>
            )}
          </div>

          {guardSchedule && activeProjectId && (
            <ScheduleGuardModal
              dict={dict}
              projectId={activeProjectId}
              schedule={guardSchedule}
              onClose={() => setGuardSchedule(null)}
              onUpdated={() => void loadAll()}
            />
          )}
        </div>
      )}

      {/* 3b. MCP GATEWAY AUDIT EVENTS */}
      {tab === "mcp_events" && <McpEventsPanel dict={dict} />}

      {/* 4. RSI SELF-EVOLUTION WORKBENCH */}
      {tab === "evolution" && (
        <div style={{ display: "grid", gap: "0.85rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.85rem" }}>
            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem" }}>
              <h4 style={{ margin: 0 }}>提交优化提案 (Role / Rule / Verification Gate / Workflow)</h4>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 110px", gap: 6 }}>
                <select className="zf-select" value={propAssetKind} onChange={(e) => setPropAssetKind(e.target.value)}>
                  <option value="verification_gate">verification_gate</option>
                  <option value="rule">rule</option>
                  <option value="role_prompt">role_prompt</option>
                  <option value="workflow_template">workflow_template</option>
                </select>
                <select className="zf-select" value={propLevel} onChange={(e) => setPropLevel(Number(e.target.value))}>
                  <option value={1}>Level 1 (安全)</option>
                  <option value={2}>Level 2 (策略)</option>
                  <option value={3}>Level 3 (重构)</option>
                </select>
              </div>
              <input className="zf-input" placeholder="优化动机与发现的问题（如 编译门禁失败率偏高）" value={propRationale} onChange={(e) => setPropRationale(e.target.value)} />
              <textarea className="zf-textarea" rows={3} value={propPatch} onChange={(e) => setPropPatch(e.target.value)} />
              <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.74rem", color: "var(--text-muted)" }}>
                <input type="checkbox" checked={propAnchored} onChange={(e) => setPropAnchored(e.target.checked)} />
                冻结锚点（Anchored）：标记后拒绝后续自动进化灰度或发布改写，防止指标刷分。
              </label>
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId}
                onClick={() =>
                  activeProjectId &&
                  propRationale.trim() &&
                  void flowExtApi
                    .createEvolutionProposal(activeProjectId, {
                      asset_kind: propAssetKind,
                      asset_name: propAnchored ? "anchor-default-asset" : "default-asset",
                      rationale: propRationale.trim(),
                      patch_content: propPatch,
                      level: propLevel,
                      diff: propAnchored ? { anchored: true } : {},
                    })
                    .then(() => {
                      setPropRationale("");
                      setPropAnchored(false);
                      ui.success("已生成进化提案");
                      return loadAll();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                生成进化提案
              </button>
            </div>

            <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <h4 style={{ margin: 0 }}>问题诊断记录 ({filteredFindings.length})</h4>
                <select className="zf-select" style={{ width: 110 }} value={findingSeverityFilter} onChange={(e) => setFindingSeverityFilter(e.target.value)}>
                  <option value="">全部级别</option>
                  <option value="critical">critical</option>
                  <option value="warning">warning</option>
                  <option value="info">info</option>
                </select>
              </div>
              <div style={{ display: "flex", gap: 6 }}>
                <select className="zf-select" style={{ width: 100 }} value={findingSeverity} onChange={(e) => setFindingSeverity(e.target.value)}>
                  <option value="warning">warning</option>
                  <option value="critical">critical</option>
                  <option value="info">info</option>
                </select>
                <input className="zf-input" placeholder="新增问题诊断结论..." value={findingTitle} onChange={(e) => setFindingTitle(e.target.value)} />
                <button
                  className="zf-btn"
                  disabled={!activeProjectId}
                  onClick={() =>
                    activeProjectId &&
                    findingTitle.trim() &&
                    void flowExtApi
                      .createEvolutionFinding(activeProjectId, {
                        asset_kind: propAssetKind,
                        title: findingTitle.trim(),
                        severity: findingSeverity,
                      })
                      .then(() => {
                        setFindingTitle("");
                        return loadAll();
                      })
                      .catch((e) => ui.error(String(e)))
                  }
                >
                  记录
                </button>
              </div>
              {filteredFindings.slice(0, 6).map((f) => (
                <div
                  key={f.id}
                  style={{
                    fontSize: "0.78rem",
                    borderBottom: "1px solid var(--border-subtle)",
                    padding: "0.3rem 0",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 8,
                    flexWrap: "wrap",
                  }}
                >
                  <span>
                    <span className="zf-badge">{f.severity}</span> <strong>{f.title}</strong> ({f.status})
                  </span>
                  <button
                    type="button"
                    className="zf-btn"
                    style={{ fontSize: "0.68rem", padding: "0.1rem 0.45rem" }}
                    onClick={() => {
                      setPropAssetKind("verification_gate");
                      setPropLevel(1);
                      setPropRationale(`将重复问题固化为静态检查: ${f.title}`);
                      setPropPatch(`# 静态检查门禁草案\n# 来源问题: ${f.title}\n- check: verify_no_regression\n- severity: ${f.severity}\n`);
                    }}
                  >
                    转为静态检查草案
                  </button>
                </div>
              ))}
            </div>
          </div>

          {proposals.map((p) => {
            const canaryPct = canaryPctMap[p.id] ?? (p.canary_percent || 25);
            const baseSr = Number(p.baseline_metrics_json?.success_rate ?? 0);
            const replaySr = Number(p.replay_metrics_json?.projected_success_rate ?? 0);
            return (
              <div key={p.id} className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <span className="zf-badge">{p.asset_kind} · L{p.level}</span>{" "}
                    <strong style={{ marginLeft: 4 }}>{p.rationale}</strong>
                  </div>
                  <span className="zf-badge">状态: {p.status} · 灰度 {p.canary_percent}%</span>
                </div>

                <div style={{ display: "flex", gap: "1rem", fontSize: "0.78rem", color: "var(--text-muted)", flexWrap: "wrap" }}>
                  <span>基线成功率: <strong>{(baseSr * 100).toFixed(1)}%</strong></span>
                  {replaySr > 0 && (
                    <span style={{ color: "var(--status-success)" }}>
                      回放预测成功率: <strong>{(replaySr * 100).toFixed(1)}%</strong>
                    </span>
                  )}
                </div>

                {p.patch_content && <DiffViewer diffText={p.patch_content} />}

                <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
                  <button
                    className="zf-btn"
                    disabled
                    title="RSI 提案真实回放引擎尚未接入（后端返回 501 Not Implemented）"
                  >
                    历史回放 Replay（后端尚未实现）
                  </button>
                  <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                    <input
                      type="range"
                      min={5}
                      max={100}
                      step={5}
                      value={canaryPct}
                      onChange={(e) => setCanaryPctMap((m) => ({ ...m, [p.id]: Number(e.target.value) }))}
                    />
                    <span style={{ fontSize: "0.75rem" }}>{canaryPct}%</span>
                    <button className="zf-btn" onClick={() => void flowExtApi.canaryProposal(p.id, canaryPct).then(loadAll).then(() => ui.info(`已设置灰度 ${canaryPct}%`)).catch((e) => ui.error(String(e)))}>
                      灰度 Canary
                    </button>
                  </div>
                  <button className="zf-btn zf-btn-primary" onClick={() => void flowExtApi.releaseProposal(p.id).then(loadAll).then(() => ui.success("已正式发布生效")).catch((e) => ui.error(String(e)))}>
                    <IconCheck size={13} /> 正式发布
                  </button>
                  <button className="zf-btn zf-btn-danger" onClick={() => void flowExtApi.rollbackProposal(p.id).then(loadAll).then(() => ui.info("已回滚提案")).catch((e) => ui.error(String(e)))}>
                    回滚
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
