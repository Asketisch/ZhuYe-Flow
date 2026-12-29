import { useMemo, useRef, useState } from "react";
import { flowApi } from "../api/client";
import { computePredecessorIds } from "../studio/dagControls";
import { collectAvailableVariables } from "../studio/variableRefs";
import type {
  AgentRoleRow,
  EdgeCondition,
  EdgeSpec,
  HarnessDescriptor,
  NodeSpec,
  WorkflowIr,
  WorkflowRecord,
} from "../types/flow";
import { InteractionSpecEditor } from "./InteractionSpecEditor";
import { VariablePicker } from "./studio/VariablePicker";
import { IconMaximize, IconSettings, IconTrash, IconX } from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";

interface Props {
  ir?: WorkflowIr;
  selectedNode: NodeSpec | null;
  selectedEdge: EdgeSpec | null;
  isFinallySelected: boolean;
  roles: AgentRoleRow[];
  harnesses: HarnessDescriptor[];
  workflows?: WorkflowRecord[];
  allNodeIds: string[];
  edges?: EdgeSpec[];
  onPatchNode: (patch: Partial<NodeSpec>) => void;
  onRenameNodeId?: (newId: string) => void;
  onOpenModelSettings?: (executorId: string) => void;
  onToggleFinally: () => void;
  onDeleteNode: () => void;
  onPatchEdge: (cond: EdgeCondition) => void;
  onDeleteEdge: () => void;
}

function appendVarExpr(current: string, expr: string): string {
  if (!current) return expr;
  const needsSpace = !current.endsWith(" ") && !current.endsWith("\n") && !current.endsWith("=");
  return `${current}${needsSpace ? " " : ""}${expr}`;
}

export function WorkflowInspectorDrawer({
  ir,
  selectedNode,
  selectedEdge,
  isFinallySelected,
  roles,
  harnesses,
  workflows = [],
  allNodeIds,
  edges,
  onPatchNode,
  onRenameNodeId,
  onOpenModelSettings,
  onToggleFinally,
  onDeleteNode,
  onPatchEdge,
  onDeleteEdge,
}: Props) {
  const ui = useUiFeedback();
  const [subTab, setSubTab] = useState<"basic" | "exec" | "interaction" | "sandbox" | "gates" | "advanced">("basic");
  const [promptModalOpen, setPromptModalOpen] = useState(false);
  const [draftId, setDraftId] = useState("");
  const [editingIdFor, setEditingIdFor] = useState<string | null>(null);
  const [probingHarness, setProbingHarness] = useState(false);
  const injectTextareaRef = useRef<HTMLTextAreaElement | null>(null);

  const variableOptions = useMemo(
    () => (ir && selectedNode ? collectAvailableVariables(ir, selectedNode.id) : []),
    [ir, selectedNode?.id],
  );

  async function handleProbeHarness(harnessId: string) {
    setProbingHarness(true);
    try {
      const res = await flowApi.probeHarness(harnessId);
      if (res.available) {
        ui.success(`${harnessId} 可用${res.version ? ` (${res.version})` : ""}`);
      } else {
        ui.error(`${harnessId} 不可用: ${res.error || "未检测到可执行文件"}`);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setProbingHarness(false);
    }
  }

  if (selectedEdge) {
    const cond = selectedEdge.condition;
    return (
      <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>
            连接边属性 · <code>{selectedEdge.source}</code> → <code>{selectedEdge.target}</code>
          </strong>
          <button className="zf-btn zf-btn-danger" onClick={onDeleteEdge}>
            <IconTrash size={13} /> 删除此边
          </button>
        </div>
        <div style={{ display: "grid", gridTemplateColumns: "180px 1fr", gap: "0.5rem", alignItems: "center" }}>
          <select
            className="zf-select"
            value={cond.type}
            onChange={(e) => {
              const t = e.target.value;
              if (t === "always") onPatchEdge({ type: "always" });
              else if (t === "on_success") onPatchEdge({ type: "on_success" });
              else if (t === "on_failure") onPatchEdge({ type: "on_failure" });
              else if (t === "default") onPatchEdge({ type: "default" });
              else if (t === "route_label") onPatchEdge({ type: "route_label", values: ["approved"] });
              else onPatchEdge({ type: "artifact_pointer", artifact: "plan", pointer: "/decision", equals: "pass" });
            }}
          >
            <option value="on_success">on_success (默认成功)</option>
            <option value="on_failure">on_failure (失败补偿)</option>
            <option value="always">always (无条件)</option>
            <option value="route_label">route_label (路由标签)</option>
            <option value="artifact_pointer">artifact_pointer (产物断言)</option>
            <option value="default">default (兜底分支)</option>
          </select>

          {cond.type === "route_label" && (
            <input
              className="zf-input"
              placeholder="逗号分隔路由标签，例如 approved,fast"
              value={cond.values.join(",")}
              onChange={(e) =>
                onPatchEdge({
                  type: "route_label",
                  values: e.target.value
                    .split(",")
                    .map((s) => s.trim())
                    .filter(Boolean),
                })
              }
            />
          )}

          {cond.type === "artifact_pointer" && (
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input
                className="zf-input"
                placeholder="产物名"
                value={cond.artifact}
                onChange={(e) => onPatchEdge({ ...cond, artifact: e.target.value })}
              />
              <input
                className="zf-input"
                placeholder="JSON Pointer (/status)"
                value={cond.pointer}
                onChange={(e) => onPatchEdge({ ...cond, pointer: e.target.value })}
              />
              <input
                className="zf-input"
                placeholder="期望值"
                value={String(cond.equals ?? "")}
                onChange={(e) => onPatchEdge({ ...cond, equals: e.target.value })}
              />
            </div>
          )}
        </div>
      </div>
    );
  }

  if (!selectedNode) return null;

  const cfg = selectedNode.config ?? {};
  const setCfg = (patch: Record<string, unknown>) =>
    onPatchNode({ config: { ...cfg, ...patch } });
  const verifyGates = selectedNode.verification ?? [];
  const artifacts = selectedNode.artifact_outputs ?? [];
  const selfLoop = selectedNode.self_loop;
  const executorKind = selectedNode.executor || "shell";
  const nodeSbx = selectedNode.sandbox ?? {};
  const patchSbx = (patch: NonNullable<NodeSpec["sandbox"]>) =>
    onPatchNode({ sandbox: { ...nodeSbx, ...patch } });

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: "0.5rem" }}>
        <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
          <strong>节点检查器 · #{selectedNode.id}</strong>
          <span className="zf-badge">{selectedNode.kind}</span>
          {selectedNode.kind === "task" && <span className="zf-badge">{executorKind}</span>}
          {isFinallySelected && <span className="zf-badge">finally_nodes</span>}
        </div>
        <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
          <button className={`zf-btn ${isFinallySelected ? "zf-btn-primary" : ""}`} onClick={onToggleFinally}>
            {isFinallySelected ? "移出 finally 收尾" : "移入 finally 收尾"}
          </button>
          <button className="zf-btn zf-btn-danger" onClick={onDeleteNode}>
            <IconTrash size={13} /> 删除节点
          </button>
        </div>
      </div>

      {/* 子检查器 Tab */}
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        {(
          [
            ["basic", "基础属性 & 节点类型"],
            ["exec", "重试 / 超时 / 返工策略"],
            ["interaction", "暂停与等待输入"],
            ["sandbox", "沙箱覆盖"],
            ["gates", `产物契约 (${artifacts.length}) & 门禁 (${verifyGates.length})`],
            ["advanced", "变量注入 & JSON Config"],
          ] as const
        ).map(([k, label]) => (
          <button
            key={k}
            className={`zf-btn ${subTab === k ? "zf-btn-primary" : ""}`}
            style={{ padding: "0.28rem 0.65rem", fontSize: "0.77rem" }}
            onClick={() => setSubTab(k)}
          >
            {label}
          </button>
        ))}
      </div>

      {subTab === "sandbox" && (
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))", gap: "0.6rem", fontSize: "0.78rem" }}>
          <label style={{ display: "grid", gap: 4 }}>
            <span>覆盖驱动 (driver)</span>
            <select
              className="zf-select"
              value={nodeSbx.driver ?? ""}
              onChange={(e) => patchSbx({ driver: e.target.value || null })}
            >
              <option value="">继承工作流</option>
              <option value="docker">docker</option>
              <option value="gvisor">gvisor</option>
              <option value="os_sandbox">os_sandbox</option>
              <option value="cow">cow</option>
              <option value="passthrough">passthrough</option>
            </select>
          </label>
          <label style={{ display: "grid", gap: 4 }}>
            <span>覆盖镜像 (image)</span>
            <input
              className="zf-input"
              placeholder="留空继承工作流"
              value={nodeSbx.image ?? ""}
              onChange={(e) => patchSbx({ image: e.target.value || null })}
            />
          </label>
          <label style={{ display: "grid", gap: 4 }}>
            <span>网络模式 (network_mode)</span>
            <select
              className="zf-select"
              value={nodeSbx.network_mode ?? ""}
              onChange={(e) => patchSbx({ network_mode: (e.target.value || null) as NonNullable<NodeSpec["sandbox"]>["network_mode"] })}
            >
              <option value="">继承工作流</option>
              <option value="none">none</option>
              <option value="allowlist">allowlist</option>
              <option value="bridge">bridge</option>
              <option value="host">host</option>
            </select>
          </label>
          <label style={{ display: "grid", gap: 4 }}>
            <span>工作目录 (working_dir)</span>
            <input
              className="zf-input"
              placeholder="/workspace"
              value={nodeSbx.working_dir ?? ""}
              onChange={(e) => patchSbx({ working_dir: e.target.value || null })}
            />
          </label>
          <label style={{ display: "grid", gap: 4 }}>
            <span>CPU 配额</span>
            <input
              className="zf-input"
              placeholder="e.g. 2.0"
              value={nodeSbx.cpu_limit ?? ""}
              onChange={(e) => patchSbx({ cpu_limit: e.target.value || null })}
            />
          </label>
          <label style={{ display: "grid", gap: 4 }}>
            <span>内存 MB</span>
            <input
              className="zf-input"
              type="number"
              placeholder="1024"
              value={nodeSbx.memory_mb ?? ""}
              onChange={(e) => patchSbx({ memory_mb: e.target.value ? Number.parseInt(e.target.value, 10) : null })}
            />
          </label>
          <label style={{ display: "grid", gap: 4, gridColumn: "1 / -1" }}>
            <span>允许域名覆盖（逗号分隔，留空继承）</span>
            <input
              className="zf-input"
              value={(nodeSbx.allowed_domains ?? []).join(", ")}
              onChange={(e) => {
                const list = e.target.value.split(",").map((s) => s.trim()).filter(Boolean);
                patchSbx({ allowed_domains: list.length ? list : null });
              }}
            />
          </label>
        </div>
      )}

      {subTab === "basic" && (
        <div style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(190px, 1fr))", gap: "0.6rem" }}>
            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>节点 ID（唯一锚点）</span>
              <div style={{ display: "flex", gap: 4 }}>
                <input
                  className="zf-input"
                  style={{ fontFamily: "var(--font-mono)" }}
                  value={editingIdFor === selectedNode.id ? draftId : selectedNode.id}
                  onFocus={() => {
                    setEditingIdFor(selectedNode.id);
                    setDraftId(selectedNode.id);
                  }}
                  onChange={(e) => setDraftId(e.target.value)}
                />
                {onRenameNodeId && editingIdFor === selectedNode.id && draftId.trim() && draftId.trim() !== selectedNode.id && (
                  <button
                    className="zf-btn zf-btn-primary"
                    style={{ fontSize: "0.75rem" }}
                    onClick={() => {
                      onRenameNodeId(draftId.trim());
                      setEditingIdFor(null);
                    }}
                  >
                    重命名
                  </button>
                )}
              </div>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>展示标题</span>
              <input
                className="zf-input"
                value={selectedNode.title}
                onChange={(e) => onPatchNode({ title: e.target.value })}
              />
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>上游分支汇合策略 (join_rule)</span>
              <select
                className="zf-select"
                value={selectedNode.join_rule || "all_success"}
                onChange={(e) =>
                  onPatchNode({ join_rule: e.target.value as NodeSpec["join_rule"] })
                }
              >
                <option value="all_success">all_success (全部上游成功)</option>
                <option value="none_failed_min_one_success">none_failed_min_one_success (至少一枝成功且无失败)</option>
                <option value="any_success">any_success (任一上游成功即推进)</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
              <span>驳回/失败返工目标 (reject_to，仅拓扑前置节点)</span>
              <select
                className="zf-select"
                value={selectedNode.reject_to || selectedNode.policy?.reject_to || ""}
                onChange={(e) => {
                  const next = e.target.value || null;
                  onPatchNode({
                    reject_to: next,
                    policy: { ...(selectedNode.policy || {}), reject_to: next },
                  });
                }}
              >
                <option value="">无返工目标</option>
                {(edges
                  ? computePredecessorIds(
                      {
                        nodes: allNodeIds.map((id) => ({ id }) as NodeSpec),
                        edges,
                      },
                      selectedNode.id,
                      false,
                    ).predecessors
                  : allNodeIds.filter((id) => id !== selectedNode.id)
                ).map((id) => (
                  <option key={id} value={id}>
                    {id}
                  </option>
                ))}
              </select>
            </label>
          </div>

          {selectedNode.kind === "agent" && (() => {
            const effHarnessId =
              selectedNode.harness ||
              roles.find((r) => r.key === selectedNode.role_ref)?.default_harness ||
              "zhuye";
            const activeHarness = harnesses.find((h) => h.id === effHarnessId);
            return (
            <div style={{ display: "grid", gap: "0.55rem", padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(170px, 1fr))", gap: "0.5rem" }}>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>绑定团队 Role</span>
                  <select
                    className="zf-select"
                    value={selectedNode.role_ref || ""}
                    onChange={(e) => onPatchNode({ role_ref: e.target.value || null })}
                  >
                    <option value="">（无显式 Role）</option>
                    {roles.map((r) => (
                      <option key={r.id} value={r.key}>
                        {r.name} ({r.key})
                      </option>
                    ))}
                  </select>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span>执行器 Harness</span>
                    <button
                      type="button"
                      className="zf-btn"
                      style={{ padding: "0.06rem 0.4rem", fontSize: "0.69rem" }}
                      disabled={probingHarness}
                      onClick={() => void handleProbeHarness(effHarnessId)}
                    >
                      {probingHarness ? "探测中…" : "探测可用性"}
                    </button>
                  </div>
                  <select
                    className="zf-select"
                    value={selectedNode.harness || ""}
                    onChange={(e) => onPatchNode({ harness: e.target.value || null })}
                  >
                    <option value="">（继承 Role / 默认）</option>
                    {harnesses.map((h) => (
                      <option key={h.id} value={h.id}>
                        {h.display_name} ({h.id})
                      </option>
                    ))}
                  </select>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span>覆盖模型 Model</span>
                    {onOpenModelSettings && (
                      <button
                        type="button"
                        className="zf-btn"
                        style={{ padding: "0.06rem 0.4rem", fontSize: "0.69rem" }}
                        onClick={() => onOpenModelSettings(effHarnessId)}
                      >
                        <IconSettings size={11} /> 配置端点
                      </button>
                    )}
                  </div>
                  <input
                    className="zf-input"
                    list="inspector-harness-models"
                    placeholder="如 claude-sonnet-4-5 / mock"
                    value={selectedNode.model || ""}
                    onChange={(e) => onPatchNode({ model: e.target.value || null })}
                  />
                  <datalist id="inspector-harness-models">
                    {(activeHarness?.models ?? []).map((m) => (
                      <option key={m.id} value={m.id}>{m.label}</option>
                    ))}
                  </datalist>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>推理深度 (effort)</span>
                  <select
                    className="zf-select"
                    value={selectedNode.effort || ""}
                    onChange={(e) => onPatchNode({ effort: e.target.value || null })}
                  >
                    <option value="">默认</option>
                    <option value="low">low (快速)</option>
                    <option value="medium">medium (均衡)</option>
                    <option value="high">high (深度)</option>
                    <option value="max">max (极限推理)</option>
                  </select>
                </label>
              </div>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", fontSize: "0.74rem" }}>
                <label style={{ display: "flex", alignItems: "center", gap: 5 }}>
                  <input
                    type="checkbox"
                    checked={Boolean(cfg.readonly)}
                    onChange={(e) => setCfg({ readonly: e.target.checked })}
                  />
                  <span>只读规划模式 (config.readonly)</span>
                </label>
                {activeHarness && (
                  <div style={{ display: "flex", gap: 4, flexWrap: "wrap", alignItems: "center", color: "var(--text-muted)" }}>
                    {activeHarness.supports_streaming && <span className="zf-badge">流式</span>}
                    {activeHarness.supports_mcp && <span className="zf-badge">MCP</span>}
                    {activeHarness.supports_hooks && <span className="zf-badge">Hooks</span>}
                    {activeHarness.supports_effort && <span className="zf-badge">推理强度</span>}
                    {activeHarness.supports_resume && <span className="zf-badge">续聊</span>}
                    {activeHarness.supports_readonly && <span className="zf-badge">只读</span>}
                    {activeHarness.supports_tool_policy && <span className="zf-badge">工具策略</span>}
                    {(activeHarness.required_env_keys?.length ?? 0) > 0 && (
                      <span>凭据: <code>{activeHarness.required_env_keys!.join(", ")}</code></span>
                    )}
                  </div>
                )}
              </div>
              <details style={{ fontSize: "0.76rem", borderTop: "1px dashed var(--border-subtle)", paddingTop: "0.45rem" }}>
                <summary style={{ cursor: "pointer", fontWeight: 500, color: "var(--text-secondary)" }}>
                  节点级运行时与能力覆盖（RuntimeProfile / Skills / MCP / Tools / Plugins）
                </summary>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(175px, 1fr))", gap: "0.5rem", marginTop: "0.5rem" }}>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>RuntimeProfile 引用</span>
                    <input
                      className="zf-input"
                      placeholder="留空继承角色"
                      value={selectedNode.runtime_profile_ref || ""}
                      onChange={(e) => onPatchNode({ runtime_profile_ref: e.target.value.trim() || null })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>只读覆盖 (readonly)</span>
                    <select
                      className="zf-select"
                      value={selectedNode.readonly === true ? "true" : selectedNode.readonly === false ? "false" : ""}
                      onChange={(e) => onPatchNode({ readonly: e.target.value === "" ? null : e.target.value === "true" })}
                    >
                      <option value="">继承上层</option>
                      <option value="true">强制只读</option>
                      <option value="false">允许读写</option>
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>Skills 覆盖（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.skills ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ skills: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>Skills 合并模式</span>
                    <select
                      className="zf-select"
                      value={selectedNode.skills_mode || "inherit"}
                      onChange={(e) => onPatchNode({ skills_mode: e.target.value as NodeSpec["skills_mode"] })}
                    >
                      <option value="inherit">inherit</option>
                      <option value="extend">extend</option>
                      <option value="replace">replace</option>
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>MCP Servers 覆盖（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.mcp_servers ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ mcp_servers: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>MCP 合并模式</span>
                    <select
                      className="zf-select"
                      value={selectedNode.mcp_mode || "inherit"}
                      onChange={(e) => onPatchNode({ mcp_mode: e.target.value as NodeSpec["mcp_mode"] })}
                    >
                      <option value="inherit">inherit</option>
                      <option value="extend">extend</option>
                      <option value="replace">replace</option>
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>allowed_tools（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.allowed_tools ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ allowed_tools: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>denied_tools（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.denied_tools ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ denied_tools: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>工具策略合并模式</span>
                    <select
                      className="zf-select"
                      value={selectedNode.tool_policy_mode || "inherit"}
                      onChange={(e) => onPatchNode({ tool_policy_mode: e.target.value as NodeSpec["tool_policy_mode"] })}
                    >
                      <option value="inherit">inherit</option>
                      <option value="extend">extend</option>
                      <option value="replace">replace</option>
                    </select>
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>enabled_plugins（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.enabled_plugins ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ enabled_plugins: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                  <label style={{ display: "grid", gap: 3 }}>
                    <span>disabled_plugins（逗号分隔）</span>
                    <input
                      className="zf-input"
                      value={(selectedNode.disabled_plugins ?? []).join(", ")}
                      onChange={(e) => onPatchNode({ disabled_plugins: e.target.value.split(",").map((s) => s.trim()).filter(Boolean) })}
                    />
                  </label>
                </div>
              </details>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                  <span>节点提示词 (node_prompt，支持 Jinja2 {"{{ nodes.id.key }}"})</span>
                  <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                    {variableOptions.length > 0 && (
                      <VariablePicker
                        options={variableOptions}
                        onInsert={(expr) =>
                          onPatchNode({ node_prompt: appendVarExpr(selectedNode.node_prompt || "", expr) })
                        }
                      />
                    )}
                    <button
                      type="button"
                      className="zf-btn"
                      style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }}
                      onClick={() => setPromptModalOpen(true)}
                    >
                      <IconMaximize size={12} /> 全屏编辑
                    </button>
                  </div>
                </div>
                <textarea
                  className="zf-textarea"
                  rows={4}
                  value={selectedNode.node_prompt || ""}
                  onChange={(e) => onPatchNode({ node_prompt: e.target.value })}
                />
              </label>
            </div>
            );
          })()}

          {selectedNode.kind === "task" && (
            <div style={{ display: "grid", gap: "0.55rem", padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem", maxWidth: 260 }}>
                <span>确定性执行器类型 (executor)</span>
                <select
                  className="zf-select"
                  value={executorKind}
                  onChange={(e) => onPatchNode({ executor: e.target.value })}
                >
                  <option value="shell">shell (沙箱命令行)</option>
                  <option value="git">git (分支/提交/推送)</option>
                  <option value="http">http (Webhook/REST 请求)</option>
                  <option value="transform">transform (JSON 数据整形)</option>
                  <option value="artifact">artifact (产物注册/导出)</option>
                  <option value="toolhub">toolhub (调用内置 ToolHub 工具)</option>
                  <option value="toolhub_verify">toolhub_verify (工具沙箱确定性测试)</option>
                  <option value="toolhub_publish">toolhub_publish (工具版本发布入库)</option>
                  <option value="toolhub_bind">toolhub_bind (复用绑定已有工具)</option>
                </select>
              </label>

              {executorKind === "shell" && (
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <span>Shell 命令 (config.command)</span>
                    <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                      {variableOptions.length > 0 && (
                        <VariablePicker
                          options={variableOptions}
                          onInsert={(expr) =>
                            setCfg({ command: appendVarExpr(String(cfg.command || ""), expr) })
                          }
                        />
                      )}
                      <button
                        type="button"
                        className="zf-btn"
                        style={{ padding: "0.18rem 0.5rem", fontSize: "0.72rem" }}
                        onClick={() => setPromptModalOpen(true)}
                      >
                        <IconMaximize size={12} /> 全屏编辑脚本
                      </button>
                    </div>
                  </div>
                  <textarea
                    className="zf-textarea"
                    rows={3}
                    style={{ fontFamily: "var(--font-mono)" }}
                    value={String(cfg.command || "")}
                    onChange={(e) => setCfg({ command: e.target.value })}
                  />
                </label>
              )}

              {executorKind === "http" && (
                <div style={{ display: "grid", gap: "0.45rem" }}>
                  <div style={{ display: "grid", gridTemplateColumns: "130px 1fr auto", gap: 6, alignItems: "center" }}>
                    <select
                      className="zf-select"
                      value={String(cfg.method || "GET")}
                      onChange={(e) => setCfg({ method: e.target.value })}
                    >
                      <option value="GET">GET</option>
                      <option value="POST">POST</option>
                      <option value="PUT">PUT</option>
                      <option value="DELETE">DELETE</option>
                    </select>
                    <input
                      className="zf-input"
                      placeholder="URL (e.g. https://api.example.com/hook)"
                      value={String(cfg.url || "")}
                      onChange={(e) => setCfg({ url: e.target.value })}
                    />
                    {variableOptions.length > 0 && (
                      <VariablePicker
                        label="URL 变量"
                        options={variableOptions}
                        onInsert={(expr) =>
                          setCfg({ url: `${String(cfg.url || "")}${expr}` })
                        }
                      />
                    )}
                  </div>
                  <div style={{ display: "grid", gap: 4 }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <span style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>可选 Request Body (JSON 或文本模板)</span>
                      {variableOptions.length > 0 && (
                        <VariablePicker
                          label="Body 变量"
                          options={variableOptions}
                          onInsert={(expr) => {
                            const cur =
                              typeof cfg.body === "string"
                                ? cfg.body
                                : cfg.body
                                  ? JSON.stringify(cfg.body, null, 2)
                                  : "";
                            setCfg({ body: appendVarExpr(cur, expr) });
                          }}
                        />
                      )}
                    </div>
                    <textarea
                      className="zf-textarea"
                      rows={2}
                      placeholder="可选 Request Body (JSON 或文本模板)"
                      value={typeof cfg.body === "string" ? cfg.body : cfg.body ? JSON.stringify(cfg.body, null, 2) : ""}
                      onChange={(e) => setCfg({ body: e.target.value })}
                    />
                  </div>
                </div>
              )}

              {executorKind === "git" && (
                <div style={{ display: "grid", gridTemplateColumns: "150px 1fr 1fr", gap: 6 }}>
                  <select
                    className="zf-select"
                    value={String(cfg.action || "status")}
                    onChange={(e) => setCfg({ action: e.target.value })}
                  >
                    <option value="status">status</option>
                    <option value="checkout">checkout</option>
                    <option value="commit">commit</option>
                    <option value="push">push</option>
                    <option value="diff">diff</option>
                  </select>
                  <input
                    className="zf-input"
                    placeholder="branch (可选)"
                    value={String(cfg.branch || "")}
                    onChange={(e) => setCfg({ branch: e.target.value })}
                  />
                  <input
                    className="zf-input"
                    placeholder="commit message (可选)"
                    value={String(cfg.message || "")}
                    onChange={(e) => setCfg({ message: e.target.value })}
                  />
                </div>
              )}

              {(executorKind === "transform" || executorKind === "artifact") && (
                <div style={{ display: "grid", gap: 6 }}>
                  <input
                    className="zf-input"
                    placeholder={executorKind === "transform" ? "提取指针或表达式 (e.g. inputs.issue_title)" : "产物路径 (e.g. dist/report.md)"}
                    value={String(cfg.path || cfg.expression || "")}
                    onChange={(e) =>
                      executorKind === "transform"
                        ? setCfg({ expression: e.target.value })
                        : setCfg({ path: e.target.value })
                    }
                  />
                </div>
              )}
            </div>
          )}

          {selectedNode.kind === "approval" && (
            <div style={{ display: "grid", gap: "0.55rem", padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>审批提示词 (prompt)</span>
                <textarea
                  className="zf-textarea"
                  rows={3}
                  value={selectedNode.prompt || ""}
                  onChange={(e) => onPatchNode({ prompt: e.target.value })}
                />
              </label>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>指派审批角色（逗号分隔，例如 maintainer,owner）</span>
                <input
                  className="zf-input"
                  value={(selectedNode.assignee_roles || []).join(", ")}
                  onChange={(e) =>
                    onPatchNode({
                      assignee_roles: e.target.value
                        .split(",")
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                />
              </label>
            </div>
          )}

          {selectedNode.kind === "discussion" && (
            <div style={{ display: "grid", gap: "0.55rem", padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>评议议题 (topic，支持 Jinja2 变量)</span>
                <textarea
                  className="zf-textarea"
                  rows={3}
                  value={selectedNode.topic || ""}
                  onChange={(e) => onPatchNode({ topic: e.target.value })}
                />
              </label>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(140px, 1fr))", gap: 8 }}>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>模式 (mode)</span>
                  <select
                    className="zf-select"
                    value={selectedNode.mode === "sequential" ? "sequential" : "concurrent"}
                    onChange={(e) => onPatchNode({ mode: e.target.value as "concurrent" | "sequential" })}
                  >
                    <option value="concurrent">concurrent</option>
                    <option value="sequential">sequential</option>
                  </select>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>最大轮数 (max_rounds)</span>
                  <input
                    className="zf-input"
                    type="number"
                    min={1}
                    max={10}
                    value={selectedNode.max_rounds ?? 3}
                    onChange={(e) => onPatchNode({ max_rounds: Number.parseInt(e.target.value, 10) || 3 })}
                  />
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>裁决输出路径</span>
                  <input
                    className="zf-input"
                    value={selectedNode.verdict_artifact || "artifacts/council_verdict.json"}
                    onChange={(e) => onPatchNode({ verdict_artifact: e.target.value })}
                  />
                </label>
              </div>
              <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                <span>Lead 主裁决角色 (role_ref)</span>
                <input
                  className="zf-input"
                  placeholder="如 tool-council-lead"
                  value={selectedNode.lead?.role_ref || ""}
                  onChange={(e) =>
                    onPatchNode({
                      lead: { ...(selectedNode.lead || {}), role_ref: e.target.value.trim() || null },
                    })
                  }
                />
              </label>
            </div>
          )}

          {selectedNode.kind === "sub_flow" && (
            <div style={{ display: "grid", gap: "0.55rem", padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 140px", gap: 8 }}>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>调用子工作流 (workflow_ref)</span>
                  <div style={{ display: "flex", gap: 4 }}>
                    <input
                      className="zf-input"
                      list="studio-wf-refs"
                      placeholder="工作流 key，如 feature-delivery"
                      value={selectedNode.workflow_ref || ""}
                      onChange={(e) => onPatchNode({ workflow_ref: e.target.value })}
                    />
                    <datalist id="studio-wf-refs">
                      {workflows.map((w) => (
                        <option key={w.id} value={w.key}>
                          {w.name}
                        </option>
                      ))}
                    </datalist>
                  </div>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>锁定版本 (可选)</span>
                  <input
                    className="zf-input"
                    type="number"
                    min={1}
                    placeholder="latest"
                    value={selectedNode.version_pin ?? ""}
                    onChange={(e) =>
                      onPatchNode({ version_pin: e.target.value ? Number(e.target.value) : null })
                    }
                  />
                </label>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>执行模式 (mode)</span>
                  <select
                    className="zf-select"
                    value={selectedNode.mode || "suspend_and_resume"}
                    onChange={(e) =>
                      onPatchNode({ mode: e.target.value as "suspend_and_resume" | "inline" })
                    }
                  >
                    <option value="suspend_and_resume">suspend_and_resume</option>
                    <option value="inline">inline</option>
                  </select>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>失败策略 (on_failure)</span>
                  <select
                    className="zf-select"
                    value={selectedNode.on_failure || "fail"}
                    onChange={(e) =>
                      onPatchNode({
                        on_failure: e.target.value as "fail" | "fallback_approval" | "continue_with_error",
                      })
                    }
                  >
                    <option value="fail">fail</option>
                    <option value="fallback_approval">fallback_approval</option>
                    <option value="continue_with_error">continue_with_error</option>
                  </select>
                </label>
                <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
                  <span>沙箱策略 (sandbox_policy)</span>
                  <select
                    className="zf-select"
                    value={selectedNode.sandbox_policy || "isolate"}
                    onChange={(e) =>
                      onPatchNode({
                        sandbox_policy: e.target.value as "isolate" | "share_parent" | "seed_from_parent",
                      })
                    }
                  >
                    <option value="isolate">isolate</option>
                    <option value="share_parent">share_parent</option>
                    <option value="seed_from_parent">seed_from_parent</option>
                  </select>
                </label>
              </div>
            </div>
          )}
        </div>
      )}

      {subTab === "exec" && (
        <div style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "flex", gap: "0.65rem", alignItems: "center", flexWrap: "wrap", fontSize: "0.8rem" }}>
            <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <input
                type="checkbox"
                checked={selectedNode.enabled !== false}
                onChange={(e) => onPatchNode({ enabled: e.target.checked })}
              />
              <span>启用节点 (enabled)</span>
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <span>重试 max_retries:</span>
              <input
                className="zf-input"
                type="number"
                min={0}
                max={5}
                style={{ width: 65 }}
                value={selectedNode.policy?.max_retries ?? 0}
                onChange={(e) =>
                  onPatchNode({
                    policy: { ...(selectedNode.policy || {}), max_retries: Number(e.target.value) || 0 },
                  })
                }
              />
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <span>返工上限 max_reworks:</span>
              <input
                className="zf-input"
                type="number"
                min={0}
                max={5}
                style={{ width: 65 }}
                value={selectedNode.policy?.max_reworks ?? 2}
                onChange={(e) =>
                  onPatchNode({
                    policy: { ...(selectedNode.policy || {}), max_reworks: Number(e.target.value) || 0 },
                  })
                }
              />
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <span>最大执行次 max_runs:</span>
              <input
                className="zf-input"
                type="number"
                min={1}
                placeholder="无限"
                style={{ width: 70 }}
                value={selectedNode.policy?.max_runs ?? ""}
                onChange={(e) =>
                  onPatchNode({
                    policy: {
                      ...(selectedNode.policy || {}),
                      max_runs: e.target.value ? Number(e.target.value) : null,
                    },
                  })
                }
              />
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <span>超时(s):</span>
              <input
                className="zf-input"
                type="number"
                min={5}
                placeholder="默认"
                style={{ width: 85 }}
                value={selectedNode.policy?.timeout_secs ?? ""}
                onChange={(e) =>
                  onPatchNode({
                    policy: {
                      ...(selectedNode.policy || {}),
                      timeout_secs: e.target.value ? Number(e.target.value) : null,
                    },
                  })
                }
              />
            </label>
          </div>
          <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
              <span>条件跳过表达式 (skip_condition，例如 inputs.skip_qa)</span>
              {variableOptions.length > 0 && (
                <VariablePicker
                  label="插入变量"
                  options={variableOptions}
                  onInsert={(expr) => {
                    const bare = expr.replace(/^\{\{\s*|\s*\}\}$/g, "");
                    onPatchNode({ skip_condition: appendVarExpr(selectedNode.skip_condition || "", bare) });
                  }}
                />
              )}
            </div>
            <input
              className="zf-input"
              placeholder="留空表示不跳过"
              value={selectedNode.skip_condition || ""}
              onChange={(e) => onPatchNode({ skip_condition: e.target.value || null })}
            />
          </label>
          {selectedNode.kind === "agent" && (
            <div style={{ display: "flex", gap: "0.6rem", alignItems: "center", flexWrap: "wrap", fontSize: "0.8rem" }}>
              <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
                <input
                  type="checkbox"
                  checked={Boolean(selfLoop?.enabled)}
                  onChange={(e) =>
                    onPatchNode({
                      self_loop: e.target.checked
                        ? { enabled: true, max_iterations: 3, on_exhausted: "human" }
                        : null,
                    })
                  }
                />
                <span>启用节点内自纠错循环 (self_loop)</span>
              </label>
              {selfLoop?.enabled && (
                <>
                  <input
                    className="zf-input"
                    type="number"
                    min={1}
                    max={8}
                    style={{ width: 70 }}
                    value={selfLoop.max_iterations}
                    onChange={(e) =>
                      onPatchNode({
                        self_loop: { ...selfLoop, max_iterations: Number(e.target.value) || 1 },
                      })
                    }
                  />
                  <select
                    className="zf-select"
                    style={{ width: 140 }}
                    value={selfLoop.on_exhausted}
                    onChange={(e) =>
                      onPatchNode({ self_loop: { ...selfLoop, on_exhausted: e.target.value } })
                    }
                  >
                    <option value="human">转人工审批 (human)</option>
                    <option value="fail">直接失败 (fail)</option>
                  </select>
                </>
              )}
            </div>
          )}
        </div>
      )}

      {subTab === "gates" && (
        <div style={{ display: "grid", gap: "0.75rem" }}>
          <div style={{ display: "grid", gap: "0.4rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span style={{ fontSize: "0.8rem", fontWeight: 600 }}>产物输出契约 ({artifacts.length})</span>
              <button
                className="zf-btn"
                style={{ fontSize: "0.76rem", padding: "0.2rem 0.55rem" }}
                onClick={() =>
                  onPatchNode({
                    artifact_outputs: [...artifacts, { name: "summary", path: "summary.md", required: false }],
                  })
                }
              >
                + 添加产物契约
              </button>
            </div>
            {artifacts.map((art, idx) => (
              <div key={idx} style={{ display: "grid", gridTemplateColumns: "1fr 1.4fr 80px auto", gap: 6, alignItems: "center" }}>
                <input
                  className="zf-input"
                  placeholder="产物名称"
                  value={art.name}
                  onChange={(e) =>
                    onPatchNode({
                      artifact_outputs: artifacts.map((a, i) => (i === idx ? { ...a, name: e.target.value } : a)),
                    })
                  }
                />
                <input
                  className="zf-input"
                  placeholder="相对路径"
                  value={art.path}
                  onChange={(e) =>
                    onPatchNode({
                      artifact_outputs: artifacts.map((a, i) => (i === idx ? { ...a, path: e.target.value } : a)),
                    })
                  }
                />
                <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: "0.75rem" }}>
                  <input
                    type="checkbox"
                    checked={art.required}
                    onChange={(e) =>
                      onPatchNode({
                        artifact_outputs: artifacts.map((a, i) => (i === idx ? { ...a, required: e.target.checked } : a)),
                      })
                    }
                  />
                  必交
                </label>
                <button
                  className="zf-btn zf-btn-danger"
                  style={{ padding: "0.25rem 0.5rem" }}
                  onClick={() =>
                    onPatchNode({ artifact_outputs: artifacts.filter((_, i) => i !== idx) })
                  }
                >
                  ×
                </button>
              </div>
            ))}
          </div>

          {selectedNode.kind === "agent" && (
            <div style={{ display: "grid", gap: "0.4rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span style={{ fontSize: "0.8rem", fontWeight: 600 }}>确定性验证门禁 ({verifyGates.length})</span>
                <button
                  className="zf-btn"
                  style={{ fontSize: "0.76rem", padding: "0.2rem 0.55rem" }}
                  onClick={() =>
                    onPatchNode({
                      verification: [...verifyGates, { name: "gate_check", commands: ["cargo test"], required: true }],
                    })
                  }
                >
                  + 添加 Gate
                </button>
              </div>
              {verifyGates.map((g, idx) => (
                <div key={idx} style={{ display: "grid", gridTemplateColumns: "150px 1fr 70px auto", gap: 6, alignItems: "center" }}>
                  <input
                    className="zf-input"
                    value={g.name}
                    onChange={(e) =>
                      onPatchNode({
                        verification: verifyGates.map((x, i) => (i === idx ? { ...x, name: e.target.value } : x)),
                      })
                    }
                  />
                  <input
                    className="zf-input"
                    placeholder="分号分隔命令"
                    value={g.commands.join("; ")}
                    onChange={(e) =>
                      onPatchNode({
                        verification: verifyGates.map((x, i) =>
                          i === idx
                            ? { ...x, commands: e.target.value.split(";").map((s) => s.trim()).filter(Boolean) }
                            : x,
                        ),
                      })
                    }
                  />
                  <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: "0.75rem" }}>
                    <input
                      type="checkbox"
                      checked={g.required}
                      onChange={(e) =>
                        onPatchNode({
                          verification: verifyGates.map((x, i) => (i === idx ? { ...x, required: e.target.checked } : x)),
                        })
                      }
                    />
                    强门禁
                  </label>
                  <button
                    className="zf-btn zf-btn-danger"
                    style={{ padding: "0.25rem 0.5rem" }}
                    onClick={() => onPatchNode({ verification: verifyGates.filter((_, i) => i !== idx) })}
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {subTab === "advanced" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.65rem" }}>
          <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
            <span>节点局部 Config (JSON)</span>
            <textarea
              className="zf-textarea"
              rows={5}
              style={{ fontFamily: "var(--font-mono)", fontSize: "0.76rem" }}
              defaultValue={JSON.stringify(selectedNode.config || {}, null, 2)}
              key={`cfg-${selectedNode.id}`}
              onBlur={(e) => {
                try {
                  const parsed = JSON.parse(e.target.value || "{}") as Record<string, unknown>;
                  onPatchNode({ config: parsed });
                } catch {
                  // 忽略未完成 JSON
                }
              }}
            />
          </label>
          <label style={{ display: "grid", gap: 4, fontSize: "0.78rem" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
              <span>变量提升 inject_variables (JSON)</span>
              {variableOptions.length > 0 && (
                <VariablePicker
                  label="插入变量"
                  options={variableOptions}
                  onInsert={(expr) => {
                    const el = injectTextareaRef.current;
                    if (!el) return;
                    const start = el.selectionStart ?? el.value.length;
                    const end = el.selectionEnd ?? el.value.length;
                    const next = `${el.value.slice(0, start)}${expr}${el.value.slice(end)}`;
                    el.value = next;
                    el.focus();
                    try {
                      const parsed = JSON.parse(next || "{}") as Record<string, unknown>;
                      onPatchNode({ inject_variables: parsed });
                    } catch {
                      // 保留编辑态，失焦时再同步合法 JSON
                    }
                  }}
                />
              )}
            </div>
            <textarea
              ref={injectTextareaRef}
              className="zf-textarea"
              rows={5}
              style={{ fontFamily: "var(--font-mono)", fontSize: "0.76rem" }}
              defaultValue={JSON.stringify(selectedNode.inject_variables || {}, null, 2)}
              key={`inj-${selectedNode.id}`}
              onBlur={(e) => {
                try {
                  const parsed = JSON.parse(e.target.value || "{}") as Record<string, unknown>;
                  onPatchNode({ inject_variables: parsed });
                } catch {
                  // 忽略未完成 JSON
                }
              }}
            />
          </label>
        </div>
      )}

      {subTab === "interaction" && (
        <InteractionSpecEditor
          node={selectedNode}
          predecessorIds={
            edges
              ? computePredecessorIds(
                  {
                    nodes: allNodeIds.map((id) => ({ id }) as NodeSpec),
                    edges,
                  },
                  selectedNode.id,
                  false,
                ).predecessors
              : allNodeIds.filter((id) => id !== selectedNode.id)
          }
          onPatchNode={onPatchNode}
        />
      )}

      {promptModalOpen && (
        <div className="zf-modal-backdrop" onClick={() => setPromptModalOpen(false)}>
          <div
            className="zf-card"
            style={{ width: "min(860px, 94vw)", display: "grid", gap: 10 }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong>
                全屏编辑器 · #{selectedNode.id} ({selectedNode.kind === "agent" ? "node_prompt" : "command"})
              </strong>
              <button className="zf-btn" onClick={() => setPromptModalOpen(false)}>
                <IconX size={14} /> 完成
              </button>
            </div>
            <textarea
              className="zf-textarea"
              rows={20}
              style={{ fontFamily: "var(--font-mono)", fontSize: "0.84rem", lineHeight: 1.55 }}
              value={
                selectedNode.kind === "agent"
                  ? selectedNode.node_prompt || ""
                  : String(cfg.command || "")
              }
              onChange={(e) =>
                selectedNode.kind === "agent"
                  ? onPatchNode({ node_prompt: e.target.value })
                  : setCfg({ command: e.target.value })
              }
            />
          </div>
        </div>
      )}
    </div>
  );
}
