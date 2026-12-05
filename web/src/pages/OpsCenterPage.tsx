import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type { WorkflowRecord } from "../types/flow";
import type {
  EvolutionFindingItem,
  EvolutionProposalItem,
  NotificationBotItem,
  NotificationDeliveryItem,
  RoomMessageItem,
  RunnerItem,
  TeamRoomItem,
} from "../types/flowExt";

interface Props {
  activeProjectId: string | null;
  workflows: WorkflowRecord[];
}

export function OpsCenterPage({ activeProjectId, workflows }: Props) {
  const [tab, setTab] = useState<"runners" | "bots" | "schedules" | "evolution">("runners");
  const [runners, setRunners] = useState<RunnerItem[]>([]);
  const [bindCode, setBindCode] = useState<string | null>(null);
  const [bots, setBots] = useState<NotificationBotItem[]>([]);
  const [deliveries, setDeliveries] = useState<NotificationDeliveryItem[]>([]);
  const [rooms, setRooms] = useState<TeamRoomItem[]>([]);
  const [activeRoomId, setActiveRoomId] = useState<string | null>(null);
  const [roomMsgs, setRoomMsgs] = useState<RoomMessageItem[]>([]);
  const [sharedScheds, setSharedScheds] = useState<Array<{ slug: string; name: string; description: string; cron_expr: string; task_mode: string; prompt_template: string }>>([]);
  const [findings, setFindings] = useState<EvolutionFindingItem[]>([]);
  const [proposals, setProposals] = useState<EvolutionProposalItem[]>([]);

  const [botName, setBotName] = useState("");
  const [botChannel, setBotChannel] = useState("feishu");
  const [botUrl, setBotUrl] = useState("");
  const [roomTitle, setRoomTitle] = useState("");
  const [roomInput, setRoomInput] = useState("");
  const [schedName, setSchedName] = useState("");
  const [schedCron, setSchedCron] = useState("0 9 * * *");
  const [schedMode, setSchedMode] = useState("ai_prompt");
  const [schedPrompt, setSchedPrompt] = useState("总结昨日运行成功率与阻塞需求");
  const [cronPreview, setCronPreview] = useState<string[]>([]);
  const [propAsset, setPropAsset] = useState("verification_gate");
  const [propRationale, setPropRationale] = useState("");
  const [propPatch, setPropPatch] = useState("- 要求生成变更前先执行全量编译检查");
  const [msg, setMsg] = useState<string | null>(null);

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
      setSharedScheds(sRes.builtins || []);
      if (activeProjectId) {
        const [rmRes, fRes, pRes] = await Promise.all([
          flowExtApi.listRooms(activeProjectId),
          flowExtApi.listEvolutionFindings(activeProjectId),
          flowExtApi.listEvolutionProposals(activeProjectId),
        ]);
        setRooms(rmRes.items);
        setFindings(fRes.items);
        setProposals(pRes.items);
      }
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  useEffect(() => {
    if (!activeRoomId) {
      setRoomMsgs([]);
      return;
    }
    void flowExtApi.listRoomMessages(activeRoomId).then((r) => setRoomMsgs(r.items));
  }, [activeRoomId]);

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
        <button className={`zf-btn ${tab === "runners" ? "zf-btn-primary" : ""}`} onClick={() => setTab("runners")}>
          远程执行机 Runners ({runners.length})
        </button>
        <button className={`zf-btn ${tab === "bots" ? "zf-btn-primary" : ""}`} onClick={() => setTab("bots")}>
          通知机器人 & 协作室 ({bots.length})
        </button>
        <button className={`zf-btn ${tab === "schedules" ? "zf-btn-primary" : ""}`} onClick={() => setTab("schedules")}>
          AI 定时任务 & 共享市场
        </button>
        <button className={`zf-btn ${tab === "evolution" ? "zf-btn-primary" : ""}`} onClick={() => setTab("evolution")}>
          RSI 自我进化工作台 ({proposals.length})
        </button>
        {msg && <span style={{ marginLeft: "auto", fontSize: "0.8rem", color: "var(--accent-amber)" }}>{msg}</span>}
      </div>

      {tab === "runners" && (
        <div style={{ display: "grid", gap: "0.8rem" }}>
          <div className="zf-card" style={{ padding: "0.85rem", display: "flex", gap: "0.6rem", alignItems: "center", flexWrap: "wrap" }}>
            <button
              className="zf-btn zf-btn-primary"
              onClick={() => void flowExtApi.createRunnerBindCode(activeProjectId, "web-runner").then((r) => setBindCode(r.bind_code))}
            >
              生成 Runner 绑定码
            </button>
            {bindCode && (
              <code style={{ fontSize: "0.78rem", background: "var(--bg-subtle)", padding: "0.3rem 0.6rem", borderRadius: 6 }}>
                zhuye-flow runner --url {window.location.origin} --bind-code {bindCode} --name dev-runner
              </code>
            )}
          </div>
          {runners.map((r) => (
            <div key={r.id} className="zf-card" style={{ padding: "0.8rem", display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <div>
                <strong>{r.name}</strong> <span className="zf-badge">{r.status}</span> <span className="zf-badge">{r.os_arch}</span>
                <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>
                  并发 {r.active_runs}/{r.run_limit} · 心跳 {new Date(r.last_heartbeat_at).toLocaleString()} ·
                  可用运行时 {(r.runtimes_json || []).filter((x) => x.available).map((x) => x.executor_id).join(", ") || "探测中"}
                </div>
              </div>
              <div style={{ display: "flex", gap: "0.4rem" }}>
                <button className="zf-btn" onClick={() => void flowExtApi.updateRunner(r.id, { allow_privileged_sandbox: !r.allow_privileged_sandbox }).then(loadAll)}>
                  特权容器: {r.allow_privileged_sandbox ? "开" : "关"}
                </button>
                <button className="zf-btn" onClick={() => void flowExtApi.deleteRunner(r.id).then(loadAll)}>删除</button>
              </div>
            </div>
          ))}
        </div>
      )}

      {tab === "bots" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>通知机器人通道 (企微 / 飞书 / 钉钉 / Webhook)</h4>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <select className="zf-select" style={{ width: 120 }} value={botChannel} onChange={(e) => setBotChannel(e.target.value)}>
                <option value="feishu">飞书</option>
                <option value="wecom">企业微信</option>
                <option value="dingtalk">钉钉</option>
                <option value="webhook">Webhook</option>
              </select>
              <input className="zf-input" placeholder="通道名称" value={botName} onChange={(e) => setBotName(e.target.value)} />
            </div>
            <input className="zf-input" placeholder="Webhook URL" value={botUrl} onChange={(e) => setBotUrl(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                botName.trim() &&
                botUrl.trim() &&
                void flowExtApi.createBot({ project_id: activeProjectId, scope: activeProjectId ? "project" : "platform", channel: botChannel, name: botName.trim(), webhook_url: botUrl.trim() }).then(() => {
                  setBotName("");
                  setBotUrl("");
                  void loadAll();
                })
              }
            >
              添加通知机器人
            </button>
            {bots.map((b) => (
              <div key={b.id} style={{ padding: "0.55rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span><strong>{b.name}</strong> <span className="zf-badge">{b.channel}</span></span>
                <div style={{ display: "flex", gap: "0.35rem" }}>
                  <button className="zf-btn" onClick={() => void flowExtApi.testBot(b.id).then(() => { setMsg("已投递测试消息"); void loadAll(); })}>测试</button>
                  <button className="zf-btn" onClick={() => void flowExtApi.deleteBot(b.id).then(loadAll)}>删除</button>
                </div>
              </div>
            ))}
            <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>
              最近投递 ({deliveries.length}): {deliveries.slice(0, 3).map((d) => `${d.event_type}:${d.status}`).join(" | ")}
            </div>
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>团队多人协作室</h4>
            {activeProjectId ? (
              <>
                <div style={{ display: "flex", gap: "0.4rem" }}>
                  <input className="zf-input" placeholder="协作室名称..." value={roomTitle} onChange={(e) => setRoomTitle(e.target.value)} />
                  <button
                    className="zf-btn zf-btn-primary"
                    onClick={() =>
                      roomTitle.trim() &&
                      void flowExtApi.createRoom(activeProjectId, roomTitle.trim()).then((rm) => {
                        setRoomTitle("");
                        setActiveRoomId(rm.id);
                        void loadAll();
                      })
                    }
                  >
                    新建
                  </button>
                </div>
                <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                  {rooms.map((rm) => (
                    <button key={rm.id} className={`zf-btn ${activeRoomId === rm.id ? "zf-btn-primary" : ""}`} onClick={() => setActiveRoomId(rm.id)}>
                      # {rm.title}
                    </button>
                  ))}
                </div>
                {activeRoomId && (
                  <div style={{ display: "grid", gap: "0.4rem" }}>
                    <div style={{ maxHeight: 180, overflowY: "auto", background: "var(--bg-subtle)", padding: "0.5rem", borderRadius: 6, fontSize: "0.82rem" }}>
                      {roomMsgs.map((m) => (
                        <div key={m.id} style={{ marginBottom: "0.3rem" }}>
                          <strong>[{m.sender_type}]</strong> {m.content}
                        </div>
                      ))}
                    </div>
                    <div style={{ display: "flex", gap: "0.4rem" }}>
                      <input className="zf-input" placeholder="在协作室发言..." value={roomInput} onChange={(e) => setRoomInput(e.target.value)} />
                      <button
                        className="zf-btn zf-btn-primary"
                        onClick={() =>
                          roomInput.trim() &&
                          void flowExtApi.postRoomMessage(activeRoomId, roomInput.trim()).then(() => {
                            setRoomInput("");
                            void flowExtApi.listRoomMessages(activeRoomId).then((r) => setRoomMsgs(r.items));
                          })
                        }
                      >
                        发送
                      </button>
                    </div>
                  </div>
                )}
              </>
            ) : (
              <div style={{ color: "var(--text-muted)", fontSize: "0.82rem" }}>请先选择项目</div>
            )}
          </div>
        </div>
      )}

      {tab === "schedules" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>新建 AI 直达 / 工作流定时任务</h4>
            <input className="zf-input" placeholder="任务名称" value={schedName} onChange={(e) => setSchedName(e.target.value)} />
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" value={schedCron} onChange={(e) => setSchedCron(e.target.value)} />
              <button className="zf-btn" onClick={() => void flowExtApi.previewCron(schedCron).then((r) => setCronPreview(r.next_occurrences))}>
                预览下次触发
              </button>
            </div>
            <select className="zf-select" value={schedMode} onChange={(e) => setSchedMode(e.target.value)}>
              <option value="ai_prompt">AI Prompt 免工作流直达 (skipDispatch)</option>
              <option value="workflow">工作流 DAG 定时派发</option>
            </select>
            <textarea className="zf-input" rows={2} value={schedPrompt} onChange={(e) => setSchedPrompt(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              disabled={!activeProjectId || !schedName.trim()}
              onClick={() =>
                activeProjectId &&
                void flowExtApi.createExtSchedule(activeProjectId, {
                  name: schedName.trim(),
                  cron_expr: schedCron.trim(),
                  task_mode: schedMode,
                  prompt_template: schedPrompt,
                  workflow_id: workflows[0]?.id,
                }).then(() => setMsg("定时任务已创建"))
              }
            >
              创建定时任务
            </button>
            {cronPreview.length > 0 && (
              <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>
                未来触发时间: {cronPreview.map((t) => new Date(t).toLocaleString()).join(" · ")}
              </div>
            )}
          </div>

          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            <h4 style={{ margin: 0 }}>共享定时任务模板市场</h4>
            {sharedScheds.map((s) => (
              <div key={s.slug} style={{ padding: "0.6rem", border: "1px solid var(--border-subtle)", borderRadius: 6, display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <div>
                  <strong>{s.name}</strong> <span className="zf-badge">{s.cron_expr}</span>
                  <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>{s.description}</div>
                </div>
                <button
                  className="zf-btn"
                  disabled={!activeProjectId}
                  onClick={() =>
                    activeProjectId &&
                    void flowExtApi.createExtSchedule(activeProjectId, {
                      name: s.name,
                      cron_expr: s.cron_expr,
                      task_mode: s.task_mode,
                      prompt_template: s.prompt_template,
                      workflow_id: workflows[0]?.id,
                    }).then(() => setMsg(`已一键安装模板「${s.name}」`))
                  }
                >
                  安装
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "evolution" && (
        <div style={{ display: "grid", gap: "0.85rem" }}>
          <div className="zf-card" style={{ padding: "0.9rem", display: "grid", gap: "0.5rem" }}>
            <h4 style={{ margin: 0 }}>发起自我进化提案 (Finding → Replay → Canary → Release / Rollback)</h4>
            <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
              <input className="zf-input" style={{ width: 180 }} placeholder="目标规则/角色 key" value={propAsset} onChange={(e) => setPropAsset(e.target.value)} />
              <input className="zf-input" style={{ flex: 1 }} placeholder="诊断动机..." value={propRationale} onChange={(e) => setPropRationale(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId || !propRationale.trim()}
                onClick={() =>
                  activeProjectId &&
                  void flowExtApi.createEvolutionProposal(activeProjectId, {
                    asset_kind: "rule",
                    asset_name: propAsset.trim(),
                    rationale: propRationale.trim(),
                    patch_content: propPatch,
                  }).then(() => {
                    setPropRationale("");
                    void loadAll();
                  })
                }
              >
                提交进化提案
              </button>
            </div>
            <textarea className="zf-input" rows={2} value={propPatch} onChange={(e) => setPropPatch(e.target.value)} />
          </div>

          {proposals.map((p) => (
            <div key={p.id} className="zf-card" style={{ padding: "0.8rem", display: "flex", justifyContent: "space-between", alignItems: "center", gap: "0.6rem" }}>
              <div>
                <strong>{p.asset_name}</strong> <span className="zf-badge">{p.status}</span> <span className="zf-badge">Canary {p.canary_percent}%</span>
                <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{p.rationale}</div>
              </div>
              <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                <button className="zf-btn" onClick={() => void flowExtApi.replayProposal(p.id).then(loadAll)}>回放验证</button>
                <button className="zf-btn" onClick={() => void flowExtApi.canaryProposal(p.id, 25).then(loadAll)}>灰度 25%</button>
                <button className="zf-btn zf-btn-primary" onClick={() => void flowExtApi.releaseProposal(p.id).then(loadAll)}>全量发布</button>
                <button className="zf-btn" onClick={() => void flowExtApi.rollbackProposal(p.id).then(loadAll)}>回滚</button>
              </div>
            </div>
          ))}

          {findings.length > 0 && (
            <div className="zf-card" style={{ padding: "0.8rem" }}>
              <strong>诊断发现 ({findings.length})</strong>
              {findings.map((f) => (
                <div key={f.id} style={{ fontSize: "0.8rem", padding: "0.3rem 0" }}>
                  <span className="zf-badge">{f.severity}</span> {f.title} ({f.status})
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
