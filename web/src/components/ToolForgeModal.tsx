import { useEffect, useState } from "react";
import { flowExtApi } from "../api/clientExt";
import { IconX } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { CapabilityExtensionMode, ToolRuntimeKind } from "../types/flowExt";

const KEBAB_KEY_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

interface Props {
  dict: I18nDict;
  projectId: string | null;
  originRunId?: string | null;
  originNodeId?: string | null;
  onClose: () => void;
  onCreated?: (forgeRunId: string) => void;
}

export function ToolForgeModal({
  dict,
  projectId,
  originRunId,
  originNodeId,
  onClose,
  onCreated,
}: Props) {
  const ui = useUiFeedback();
  const [title, setTitle] = useState("");
  const [desiredKey, setDesiredKey] = useState("");
  const [runtime, setRuntime] = useState<ToolRuntimeKind>("script");
  const [mode, setMode] = useState<CapabilityExtensionMode>(
    originRunId ? "wait_and_resume" : "async",
  );
  const [problem, setProblem] = useState("");
  const [expectedOutput, setExpectedOutput] = useState("");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !submitting) {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, submitting]);

  async function handleSubmit() {
    if (!title.trim() || !problem.trim()) {
      ui.error("请填写能力需求标题与痛点描述");
      return;
    }
    const cleanKey = desiredKey.trim();
    if (cleanKey && !KEBAB_KEY_RE.test(cleanKey)) {
      ui.error("工具 Key 必须为小写 kebab-case（仅限字母、数字与连字符）");
      return;
    }
    setSubmitting(true);
    try {
      const res = await flowExtApi.createCapabilityRequest({
        project_id: projectId,
        origin_run_id: originRunId ?? null,
        origin_node_id: originNodeId ?? null,
        mode,
        title: title.trim(),
        problem_statement: problem.trim(),
        desired_tool_key: cleanKey || null,
        suggested_runtime: runtime,
        expected_output: expectedOutput.trim() || undefined,
      });
      ui.success(`已触发独立造工具工作流 #${res.forge_run.id.slice(0, 8)}`);
      onCreated?.(res.forge_run.id);
      onClose();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="zf-modal-backdrop" onClick={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label={dict.toolForgeModalTitle}
        className="zf-card"
        style={{ width: "min(580px, 94vw)", display: "grid", gap: "0.7rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>{dict.toolForgeModalTitle}</strong>
          <button className="zf-btn" onClick={onClose} aria-label={dict.close}>
            <IconX size={14} />
          </button>
        </div>

        <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
          <span>{dict.toolForgeTitleLabel}</span>
          <input
            className="zf-input"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="例如：CSV 转 Markdown 汇总表组装器"
          />
        </label>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.6rem" }}>
          <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
            <span>{dict.toolForgeKeyLabel}</span>
            <input
              className="zf-input"
              value={desiredKey}
              onChange={(e) => setDesiredKey(e.target.value)}
              placeholder="csv-markdown-assembler"
            />
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
            <span>{dict.toolForgeRuntimeLabel}</span>
            <select
              className="zf-select"
              value={runtime}
              onChange={(e) => setRuntime(e.target.value as ToolRuntimeKind)}
            >
              <option value="script">script (Python / Shell / Node 沙箱脚本)</option>
              <option value="composite">composite (多工具编排 + Jinja2 动态内容组装)</option>
              <option value="http_template">http_template (声明式 HTTP + Vault 密钥)</option>
              <option value="wasm">wasm (进程内 WASI 组件，高安全隔离)</option>
              <option value="mcp_adapter">mcp_adapter (复用/封装 MCP 能力)</option>
            </select>
          </label>
        </div>

        <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
          <span>{dict.toolForgeModeLabel}</span>
          <select
            className="zf-select"
            value={mode}
            onChange={(e) => setMode(e.target.value as CapabilityExtensionMode)}
          >
            <option value="async">async（后台异步造工具，完成后沉淀入 ToolHub 供复用）</option>
            <option value="wait_and_resume">wait_and_resume（挂起当前 Run，发布后自动热加载续跑）</option>
          </select>
        </label>

        <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
          <span>{dict.toolForgeProblemLabel}</span>
          <textarea
            className="zf-input"
            rows={4}
            value={problem}
            onChange={(e) => setProblem(e.target.value)}
            placeholder="描述需要解决的复杂问题、输入参数结构、边界条件或动态内容组装规则..."
          />
        </label>

        <label style={{ display: "grid", gap: 4, fontSize: "0.82rem" }}>
          <span>{dict.toolForgeExpectedLabel}</span>
          <input
            className="zf-input"
            value={expectedOutput}
            onChange={(e) => setExpectedOutput(e.target.value)}
            placeholder="例如：JSON 对象 { valid: boolean, summary: string }"
          />
        </label>

        <div style={{ display: "flex", justifyContent: "flex-end", gap: "0.5rem" }}>
          <button className="zf-btn" onClick={onClose} disabled={submitting}>
            {dict.cancel}
          </button>
          <button className="zf-btn zf-btn-primary" onClick={() => void handleSubmit()} disabled={submitting}>
            {submitting ? dict.loading : dict.toolForgeSubmit}
          </button>
        </div>
      </div>
    </div>
  );
}
