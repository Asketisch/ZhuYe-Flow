import { useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import type { Locale } from "../i18n/translations";
import type { ProjectRecord } from "../types/flow";
import { IconCheck, IconCopy } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";

interface Props {
  open: boolean;
  locale: Locale;
  onClose: () => void;
  projects: ProjectRecord[];
  activeProjectId: string | null;
  onSelectProject: (id: string) => void;
  onNavigate: (tab: string) => void;
  onRefreshProjects?: () => Promise<void> | void;
}

export function QuickAccessWizard({
  open,
  locale,
  onClose,
  projects,
  activeProjectId,
  onSelectProject,
  onNavigate,
  onRefreshProjects,
}: Props) {
  const isZh = locale === "zh";
  const ui = useUiFeedback();
  const [step, setStep] = useState(1);
  const [newSlug, setNewSlug] = useState("");
  const [newName, setNewName] = useState("");
  const [patName, setPatName] = useState("local-cli-access");
  const [issuedToken, setIssuedToken] = useState<string | null>(null);
  const [bindCode, setBindCode] = useState<string | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  if (!open) return null;

  const originUrl =
    typeof window !== "undefined" && window.location?.origin
      ? window.location.origin
      : "http://localhost:8090";

  function copySnippet(key: string, value: string) {
    navigator.clipboard?.writeText(value).catch(() => {});
    setCopiedId(key);
    ui.success(isZh ? "已复制到剪贴板" : "Copied to clipboard");
    window.setTimeout(() => setCopiedId(null), 1600);
  }

  async function handleQuickCreateProject() {
    if (!newSlug.trim() || !newName.trim()) {
      setMsg(isZh ? "请输入项目 Slug 与名称" : "Please enter project slug & name");
      return;
    }
    try {
      const p = await flowApi.createProject(newSlug.trim(), newName.trim());
      await onRefreshProjects?.();
      onSelectProject(p.id);
      setNewSlug("");
      setNewName("");
      setMsg(isZh ? `已创建并切换至项目「${p.name}」` : `Created project "${p.name}"`);
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleIssuePat() {
    try {
      const res = await flowExtApi.createApiToken(patName.trim() || "quickstart");
      setIssuedToken(res.token);
      setMsg(
        isZh
          ? "已生成 Personal API Token，可用于 MCP 网关或 CLI 访问。"
          : "Issued Personal API Token for MCP gateway and CLI usage.",
      );
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleBindCode() {
    try {
      const res = await flowExtApi.createRunnerBindCode(activeProjectId, "quickstart-runner");
      setBindCode(res.bind_code);
      setMsg(isZh ? "已生成一次性执行机绑定码（30 分钟有效）。" : "Generated 30-min runner bind code.");
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  const patSnippet = issuedToken
    ? `export ZHUYE_FLOW_URL="${originUrl}"\nexport ZHUYE_FLOW_TOKEN="${issuedToken}"\nzhuye-flow mcp`
    : "";
  const runnerSnippet = bindCode
    ? `zhuye-flow runner --url ${originUrl} --bind-code ${bindCode} --name my-workstation`
    : "";

  const goStep = (s: number) => {
    setMsg(null);
    setStep(s);
  };

  return (
    <div className="zf-modal-backdrop" onClick={onClose}>
      <div
        className="zf-card"
        style={{ width: "min(680px, 94vw)", padding: "1.25rem", display: "grid", gap: "0.9rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h3 style={{ margin: 0 }}>
            {isZh ? `ZhuYe-Flow 四步快速接入向导（步骤 ${step} / 4）` : `Quick Setup Wizard (${step} / 4)`}
          </h3>
          <button className="zf-btn" onClick={onClose}>
            {isZh ? "关闭" : "Close"}
          </button>
        </div>

        <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
          {[1, 2, 3, 4].map((s) => (
            <button
              key={s}
              className={`zf-btn ${step === s ? "zf-btn-primary" : ""}`}
              style={{ flex: 1, fontSize: "0.78rem" }}
              onClick={() => goStep(s)}
            >
              {s}.{" "}
              {s === 1
                ? isZh
                  ? "确认工作项目"
                  : "Select Project"
                : s === 2
                  ? isZh
                    ? "签发 API 密钥"
                    : "Issue API Key"
                  : s === 3
                    ? isZh
                      ? "接入执行机"
                      : "Bind Runner"
                    : isZh
                      ? "开始使用"
                      : "Launch"}
            </button>
          ))}
        </div>

        {step === 1 && (
          <div style={{ display: "grid", gap: "0.65rem" }}>
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
              {isZh
                ? "选择当前要协同的项目（工作流、知识库、需求与凭据均按项目隔离）："
                : "Select active workspace project:"}
            </div>
            {projects.length > 0 && (
              <select
                className="zf-select"
                value={activeProjectId || ""}
                onChange={(e) => onSelectProject(e.target.value)}
              >
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.slug})
                  </option>
                ))}
              </select>
            )}
            <div
              style={{
                padding: "0.65rem",
                borderRadius: 8,
                background: "var(--bg-subtle)",
                display: "grid",
                gap: 6,
              }}
            >
              <div style={{ fontSize: "0.78rem", fontWeight: 600 }}>
                {isZh ? "或快速创建一个新项目：" : "Or create a new project:"}
              </div>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                <input
                  className="zf-input"
                  style={{ flex: "1 1 130px" }}
                  placeholder="slug (e.g. core-api)"
                  value={newSlug}
                  onChange={(e) => setNewSlug(e.target.value)}
                />
                <input
                  className="zf-input"
                  style={{ flex: "1 1 160px" }}
                  placeholder={isZh ? "项目名称" : "Project Name"}
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                />
                <button className="zf-btn" onClick={() => void handleQuickCreateProject()}>
                  {isZh ? "创建" : "Create"}
                </button>
              </div>
            </div>
          </div>
        )}

        {step === 2 && (
          <div style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
              {isZh
                ? "创建 `zf_pat_` 访问令牌，用于对接外部 Agent CLI 或 MCP 网关："
                : "Create a `zf_pat_` Personal Access Token for MCP & CLI integrations:"}
            </div>
            <div style={{ display: "flex", gap: "0.5rem" }}>
              <input className="zf-input" value={patName} onChange={(e) => setPatName(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => void handleIssuePat()}>
                {isZh ? "立即生成 PAT" : "Issue PAT"}
              </button>
            </div>
            {issuedToken && (
              <div style={{ position: "relative" }}>
                <pre
                  style={{
                    margin: 0,
                    padding: "0.7rem",
                    background: "var(--bg-subtle)",
                    borderRadius: 6,
                    fontSize: "0.78rem",
                    overflowX: "auto",
                  }}
                >
                  {patSnippet}
                </pre>
                <button
                  className="zf-btn"
                  style={{ position: "absolute", top: 6, right: 6, padding: "0.2rem 0.5rem", fontSize: 11 }}
                  onClick={() => copySnippet("pat", patSnippet)}
                >
                  {copiedId === "pat" ? <IconCheck size={12} /> : <IconCopy size={12} />}
                  <span>{copiedId === "pat" ? "OK" : isZh ? "复制" : "Copy"}</span>
                </button>
              </div>
            )}
          </div>
        )}

        {step === 3 && (
          <div style={{ display: "grid", gap: "0.6rem" }}>
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>
              {isZh
                ? "可选：将你本地开发机或内网服务器注册为远程 Runner（免上传本地凭据）："
                : "Optional: bind your local workstation or private host as a Runner:"}
            </div>
            <button className="zf-btn zf-btn-primary" onClick={() => void handleBindCode()}>
              {isZh ? "生成一次性 Runner 绑定码" : "Generate Bind Code"}
            </button>
            {bindCode && (
              <div style={{ position: "relative" }}>
                <pre
                  style={{
                    margin: 0,
                    padding: "0.7rem",
                    background: "var(--bg-subtle)",
                    borderRadius: 6,
                    fontSize: "0.78rem",
                    overflowX: "auto",
                  }}
                >
                  {runnerSnippet}
                </pre>
                <button
                  className="zf-btn"
                  style={{ position: "absolute", top: 6, right: 6, padding: "0.2rem 0.5rem", fontSize: 11 }}
                  onClick={() => copySnippet("runner", runnerSnippet)}
                >
                  {copiedId === "runner" ? <IconCheck size={12} /> : <IconCopy size={12} />}
                  <span>{copiedId === "runner" ? "OK" : isZh ? "复制" : "Copy"}</span>
                </button>
              </div>
            )}
          </div>
        )}

        {step === 4 && (
          <div style={{ display: "grid", gap: "0.65rem" }}>
            <div style={{ fontSize: "0.88rem" }}>
              {isZh ? "一切就绪！推荐立即体验以下核心工作区：" : "Everything is ready. Choose where to begin:"}
            </div>
            <div style={{ display: "flex", gap: "0.6rem", flexWrap: "wrap" }}>
              <button className="zf-btn zf-btn-primary" onClick={() => { onNavigate("workbench"); onClose(); }}>
                {isZh ? "前往 AI 对话工作台" : "Open AI Workbench"}
              </button>
              <button className="zf-btn" onClick={() => { onNavigate("studio"); onClose(); }}>
                {isZh ? "前往可视化工作流编排" : "Open Workflow Studio"}
              </button>
              <button className="zf-btn" onClick={() => { onNavigate("markets"); onClose(); }}>
                {isZh ? "安装 MCP 与 SkillHub 能力" : "Explore Markets"}
              </button>
            </div>
          </div>
        )}

        {msg && <div style={{ fontSize: "0.8rem", color: "var(--accent-amber)" }}>{msg}</div>}
        <div style={{ display: "flex", justifyContent: "space-between" }}>
          <button className="zf-btn" disabled={step === 1} onClick={() => goStep(Math.max(1, step - 1))}>
            {isZh ? "上一步" : "Back"}
          </button>
          <button className="zf-btn zf-btn-primary" onClick={() => (step < 4 ? goStep(step + 1) : onClose())}>
            {step < 4 ? (isZh ? "下一步" : "Next") : isZh ? "完成向导" : "Finish"}
          </button>
        </div>
      </div>
    </div>
  );
}
