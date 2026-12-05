import { useState } from "react";
import { flowExtApi } from "../api/clientExt";
import type { ProjectRecord } from "../types/flow";

interface Props {
  open: boolean;
  onClose: () => void;
  projects: ProjectRecord[];
  activeProjectId: string | null;
  onSelectProject: (id: string) => void;
  onNavigate: (tab: string) => void;
}

export function QuickAccessWizard({
  open,
  onClose,
  projects,
  activeProjectId,
  onSelectProject,
  onNavigate,
}: Props) {
  const [step, setStep] = useState(1);
  const [patName, setPatName] = useState("local-cli-access");
  const [issuedToken, setIssuedToken] = useState<string | null>(null);
  const [bindCode, setBindCode] = useState<string | null>(null);
  const [msg, setMsg] = useState<string | null>(null);

  if (!open) return null;

  async function handleIssuePat() {
    try {
      const res = await flowExtApi.createApiToken(patName.trim() || "quickstart");
      setIssuedToken(res.token);
      setMsg("已生成 Personal API Token，可用于 `zhuye-flow mcp` 或外部 CLI 访问。");
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleBindCode() {
    try {
      const res = await flowExtApi.createRunnerBindCode(activeProjectId, "quickstart-runner");
      setBindCode(res.bind_code);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0,0,0,0.65)",
        zIndex: 998,
        display: "grid",
        placeItems: "center",
      }}
      onClick={onClose}
    >
      <div
        className="zf-card"
        style={{ width: "min(680px, 92vw)", padding: "1.25rem", display: "grid", gap: "0.9rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h3 style={{ margin: 0 }}>ZhuYe-Flow 四步快速接入向导（步骤 {step} / 4）</h3>
          <button className="zf-btn" onClick={onClose}>关闭</button>
        </div>

        <div style={{ display: "flex", gap: "0.4rem" }}>
          {[1, 2, 3, 4].map((s) => (
            <button
              key={s}
              className={`zf-btn ${step === s ? "zf-btn-primary" : ""}`}
              style={{ flex: 1 }}
              onClick={() => setStep(s)}
            >
              {s}. {s === 1 ? "确认工作项目" : s === 2 ? "签发 API 密钥" : s === 3 ? "接入本地执行机" : "进入工作台"}
            </button>
          ))}
        </div>

        {step === 1 && (
          <div style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ fontSize: "0.85rem", color: "var(--text-muted)" }}>
              选择当前要协同的项目，所有工作流、知识库与需求都会隔离到该项目下：
            </div>
            <select
              className="zf-select"
              value={activeProjectId || ""}
              onChange={(e) => onSelectProject(e.target.value)}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.name} ({p.slug})</option>
              ))}
            </select>
          </div>
        )}

        {step === 2 && (
          <div style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ fontSize: "0.85rem", color: "var(--text-muted)" }}>
              创建 `zf_pat_` 访问令牌，用于对接外部 Claude Code / Codex MCP 网关：
            </div>
            <div style={{ display: "flex", gap: "0.5rem" }}>
              <input className="zf-input" value={patName} onChange={(e) => setPatName(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => void handleIssuePat()}>
                立即生成 PAT
              </button>
            </div>
            {issuedToken && (
              <pre style={{ margin: 0, padding: "0.6rem", background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.78rem", overflowX: "auto" }}>
                {`export ZHUYE_FLOW_URL="http://localhost:8090"\nexport ZHUYE_FLOW_TOKEN="${issuedToken}"\nzhuye-flow mcp`}
              </pre>
            )}
          </div>
        )}

        {step === 3 && (
          <div style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ fontSize: "0.85rem", color: "var(--text-muted)" }}>
              可选：将你本地开发机或内网服务器注册为远程 Runner（免上传本地凭据）：
            </div>
            <button className="zf-btn zf-btn-primary" onClick={() => void handleBindCode()}>
              生成一次性 Runner 绑定码
            </button>
            {bindCode && (
              <pre style={{ margin: 0, padding: "0.6rem", background: "var(--bg-subtle)", borderRadius: 6, fontSize: "0.78rem", overflowX: "auto" }}>
                {`zhuye-flow runner --url http://localhost:8090 --bind-code ${bindCode} --name my-mac`}
              </pre>
            )}
          </div>
        )}

        {step === 4 && (
          <div style={{ display: "grid", gap: "0.65rem" }}>
            <div style={{ fontSize: "0.88rem" }}>一切就绪！推荐立即体验：</div>
            <div style={{ display: "flex", gap: "0.6rem", flexWrap: "wrap" }}>
              <button className="zf-btn zf-btn-primary" onClick={() => { onNavigate("workbench"); onClose(); }}>
                前往 AI 对话工作台
              </button>
              <button className="zf-btn" onClick={() => { onNavigate("studio"); onClose(); }}>
                前往可视化工作流编排
              </button>
              <button className="zf-btn" onClick={() => { onNavigate("markets"); onClose(); }}>
                安装 MCP 与 SkillHub 能力
              </button>
            </div>
          </div>
        )}

        {msg && <div style={{ fontSize: "0.8rem", color: "var(--accent-amber)" }}>{msg}</div>}
        <div style={{ display: "flex", justifyContent: "space-between" }}>
          <button className="zf-btn" disabled={step === 1} onClick={() => setStep((s) => Math.max(1, s - 1))}>上一步</button>
          <button className="zf-btn zf-btn-primary" onClick={() => (step < 4 ? setStep((s) => s + 1) : onClose())}>
            {step < 4 ? "下一步" : "完成向导"}
          </button>
        </div>
      </div>
    </div>
  );
}
