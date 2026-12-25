import { useState } from "react";
import { flowApi } from "../api/client";
import type { AgentRoleRow, HarnessDescriptor, WorkflowManagerSpec } from "../types/flow";
import { useUiFeedback } from "./ui/ToastProvider";

interface Props {
  value?: WorkflowManagerSpec | null;
  roles: AgentRoleRow[];
  harnesses: HarnessDescriptor[];
  onChange: (next: WorkflowManagerSpec | null) => void;
}

const DEFAULT_SPEC: WorkflowManagerSpec = {
  enabled: true,
  role_ref: null,
  harness: "zhuye",
  model: null,
  effort: null,
  prompt: null,
  readonly: true,
  on_node_failure: true,
  on_workflow_complete: true,
  allow_completion_rework: false,
  max_interventions: 3,
  timeout_secs: 300,
  on_exhausted: "fail",
  on_manager_error: "fail",
  allowed_next_workflows: [],
  max_entry_log_chars: 4000,
  max_inline_cache_chars: 24000,
};

export function ManagerSpecEditor({ value, roles, harnesses, onChange }: Props) {
  const ui = useUiFeedback();
  const [probing, setProbing] = useState(false);
  const spec = value ?? { ...DEFAULT_SPEC, enabled: false };
  const update = (patch: Partial<WorkflowManagerSpec>) => onChange({ ...spec, ...patch });
  const activeHarness = harnesses.find((h) => h.id === (spec.harness || "zhuye"));

  async function probeCurrentHarness() {
    const hid = spec.harness || "zhuye";
    setProbing(true);
    try {
      const res = await flowApi.probeHarness(hid);
      if (res.available) {
        ui.success(`${hid} 可用${res.version ? ` (${res.version})` : ""}`);
      } else {
        ui.error(`${hid} 不可用: ${res.error || "未检测到可执行文件"}`);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setProbing(false);
    }
  }

  return (
    <div style={{ padding: 10, borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: 8 }}>
      <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.82rem", fontWeight: 600 }}>
        <input
          type="checkbox"
          checked={Boolean(value?.enabled)}
          onChange={(e) => {
            if (e.target.checked) {
              onChange({ ...DEFAULT_SPEC, ...(value || {}), enabled: true });
            } else {
              onChange(null);
            }
          }}
        />
        启用工作流级管理 Agent（正常节点仅写日志缓存，失败或结束时激活决策）
      </label>

      {value?.enabled && (
        <div style={{ display: "grid", gap: 8 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 110px", gap: 6 }}>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>绑定角色 (role_ref)</span>
              <select
                className="zf-select"
                value={spec.role_ref || ""}
                onChange={(e) => update({ role_ref: e.target.value || null })}
              >
                <option value="">默认监督者</option>
                {roles.map((r) => (
                  <option key={r.id} value={r.key}>{r.name} ({r.key})</option>
                ))}
              </select>
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Harness</span>
                <button
                  type="button"
                  className="zf-btn"
                  style={{ padding: "0.05rem 0.35rem", fontSize: "0.68rem" }}
                  disabled={probing}
                  onClick={() => void probeCurrentHarness()}
                >
                  {probing ? "探测中…" : "探测"}
                </button>
              </div>
              <select
                className="zf-select"
                value={spec.harness || "zhuye"}
                onChange={(e) => update({ harness: e.target.value || null })}
              >
                {harnesses.map((h) => (
                  <option key={h.id} value={h.id}>{h.display_name} ({h.id})</option>
                ))}
              </select>
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>模型覆写 (model)</span>
              <input
                className="zf-input"
                list="manager-harness-models"
                placeholder="可选，如 mock"
                value={spec.model || ""}
                onChange={(e) => update({ model: e.target.value || null })}
              />
              <datalist id="manager-harness-models">
                {(activeHarness?.models ?? []).map((m) => (
                  <option key={m.id} value={m.id}>{m.label}</option>
                ))}
              </datalist>
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>推理强度</span>
              <select
                className="zf-select"
                value={spec.effort || ""}
                onChange={(e) => update({ effort: e.target.value || null })}
              >
                <option value="">默认</option>
                <option value="low">low</option>
                <option value="medium">medium</option>
                <option value="high">high</option>
                <option value="max">max</option>
              </select>
            </label>
          </div>
          {activeHarness && (
            <div style={{ display: "flex", gap: 4, flexWrap: "wrap", alignItems: "center", fontSize: "0.7rem", color: "var(--text-muted)" }}>
              {activeHarness.supports_streaming && <span className="zf-badge">流式</span>}
              {activeHarness.supports_mcp && <span className="zf-badge">MCP</span>}
              {activeHarness.supports_hooks && <span className="zf-badge">Hooks</span>}
              {activeHarness.supports_effort && <span className="zf-badge">推理强度</span>}
              {activeHarness.supports_readonly && <span className="zf-badge">只读</span>}
              {(activeHarness.required_env_keys?.length ?? 0) > 0 && (
                <span>凭据: <code>{activeHarness.required_env_keys!.join(", ")}</code></span>
              )}
            </div>
          )}

          <div style={{ display: "flex", gap: 12, flexWrap: "wrap", fontSize: "0.78rem" }}>
            <label style={{ display: "flex", alignItems: "center", gap: 5 }}>
              <input
                type="checkbox"
                checked={spec.on_node_failure ?? true}
                onChange={(e) => update({ on_node_failure: e.target.checked })}
              />
              节点失败时激活（无静态 OnFailure 边）
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 5 }}>
              <input
                type="checkbox"
                checked={spec.on_workflow_complete ?? true}
                onChange={(e) => update({ on_workflow_complete: e.target.checked })}
              />
              工作流结束时复盘全量日志
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 5 }}>
              <input
                type="checkbox"
                checked={spec.allow_completion_rework ?? false}
                onChange={(e) => update({ allow_completion_rework: e.target.checked })}
              />
              允许终态返工回跳
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 5 }}>
              <input
                type="checkbox"
                checked={spec.readonly ?? true}
                onChange={(e) => update({ readonly: e.target.checked })}
              />
              只读分析模式 (readonly)
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 1fr", gap: 6 }}>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>最大故障介入</span>
              <input
                type="number"
                min={0}
                max={20}
                className="zf-input"
                value={spec.max_interventions ?? 3}
                onChange={(e) => update({ max_interventions: Math.max(0, Number(e.target.value) || 0) })}
              />
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>预算耗尽兜底</span>
              <select
                className="zf-select"
                value={spec.on_exhausted || "fail"}
                onChange={(e) => update({ on_exhausted: e.target.value })}
              >
                <option value="fail">fail (终止 Run)</option>
                <option value="human">human (转人工)</option>
              </select>
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>异常兜底</span>
              <select
                className="zf-select"
                value={spec.on_manager_error || "fail"}
                onChange={(e) => update({ on_manager_error: e.target.value })}
              >
                <option value="fail">fail</option>
                <option value="human">human</option>
                <option value="ignore">ignore (终态忽略)</option>
              </select>
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>超时秒数</span>
              <input
                type="number"
                min={10}
                className="zf-input"
                value={spec.timeout_secs ?? 300}
                onChange={(e) => update({ timeout_secs: Math.max(10, Number(e.target.value) || 300) })}
              />
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6 }}>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>下游工作流白名单 (逗号分隔)</span>
              <input
                className="zf-input"
                placeholder="留空允许同项目任意工作流"
                value={(spec.allowed_next_workflows || []).join(",")}
                onChange={(e) =>
                  update({
                    allowed_next_workflows: e.target.value
                      .split(",")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>单节点日志上限 (字符)</span>
              <input
                type="number"
                min={200}
                max={100000}
                className="zf-input"
                value={spec.max_entry_log_chars ?? 4000}
                onChange={(e) => update({ max_entry_log_chars: Math.max(200, Number(e.target.value) || 4000) })}
              />
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
              <span>内联缓存上限 (字符)</span>
              <input
                type="number"
                min={500}
                max={200000}
                className="zf-input"
                value={spec.max_inline_cache_chars ?? 24000}
                onChange={(e) => update({ max_inline_cache_chars: Math.max(500, Number(e.target.value) || 24000) })}
              />
            </label>
          </div>

          <label style={{ display: "grid", gap: 3, fontSize: "0.75rem" }}>
            <span>自定义管理提示词（可选，支持 Jinja2 严格变量）</span>
            <textarea
              className="zf-textarea"
              rows={2}
              placeholder="例如：优先尝试原地重试瞬时错误；测试失败超过两次则转人工审查。"
              value={spec.prompt || ""}
              onChange={(e) => update({ prompt: e.target.value || null })}
            />
          </label>
        </div>
      )}
    </div>
  );
}
