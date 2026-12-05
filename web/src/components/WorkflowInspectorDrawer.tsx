import type { AgentRoleRow, EdgeCondition, EdgeSpec, HarnessDescriptor, NodeSpec } from "../types/flow";

interface Props {
  selectedNode: NodeSpec | null;
  selectedEdge: EdgeSpec | null;
  isFinallySelected: boolean;
  roles: AgentRoleRow[];
  harnesses: HarnessDescriptor[];
  allNodeIds: string[];
  onPatchNode: (patch: Partial<NodeSpec>) => void;
  onToggleFinally: () => void;
  onDeleteNode: () => void;
  onPatchEdge: (cond: EdgeCondition) => void;
  onDeleteEdge: () => void;
}

export function WorkflowInspectorDrawer({
  selectedNode,
  selectedEdge,
  isFinallySelected,
  roles,
  harnesses,
  allNodeIds,
  onPatchNode,
  onToggleFinally,
  onDeleteNode,
  onPatchEdge,
  onDeleteEdge,
}: Props) {
  if (selectedEdge) {
    const cond = selectedEdge.condition;
    return (
      <div className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>
            连接边属性 · {selectedEdge.source} → {selectedEdge.target}
          </strong>
          <button className="zf-btn zf-btn-danger" onClick={onDeleteEdge}>
            删除此边
          </button>
        </div>
        <div style={{ display: "grid", gridTemplateColumns: "180px 1fr", gap: "0.5rem", alignItems: "center" }}>
          <select
            className="zf-select"
            value={cond.type}
            onChange={(e) => {
              const t = e.target.value as EdgeCondition["type"];
              if (t === "route_label") onPatchEdge({ type: "route_label", values: ["next"] });
              else if (t === "artifact_pointer") {
                onPatchEdge({ type: "artifact_pointer", artifact: "result", pointer: "/ok", equals: true });
              } else {
                onPatchEdge({ type: t });
              }
            }}
          >
            <option value="on_success">成功时触发 (on_success)</option>
            <option value="on_failure">失败补偿 (on_failure)</option>
            <option value="always">总是触发 (always)</option>
            <option value="route_label">路由标签命中 (route_label)</option>
            <option value="artifact_pointer">JSON产物指针 (artifact_pointer)</option>
            <option value="default">兜底默认 (default)</option>
          </select>

          {cond.type === "route_label" && (
            <input
              className="zf-input"
              value={cond.values.join(",")}
              onChange={(e) =>
                onPatchEdge({
                  type: "route_label",
                  values: e.target.value.split(",").map((s) => s.trim()).filter(Boolean),
                })
              }
              placeholder="逗号分隔路由标签 e.g. fast,approved"
            />
          )}

          {cond.type === "artifact_pointer" && (
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: "0.4rem" }}>
              <input
                className="zf-input"
                value={cond.artifact}
                onChange={(e) => onPatchEdge({ ...cond, artifact: e.target.value })}
                placeholder="产物名"
              />
              <input
                className="zf-input"
                value={cond.pointer}
                onChange={(e) => onPatchEdge({ ...cond, pointer: e.target.value })}
                placeholder="JSON Pointer e.g. /ok"
              />
              <input
                className="zf-input"
                value={String(cond.equals ?? "")}
                onChange={(e) => {
                  const v = e.target.value;
                  onPatchEdge({
                    ...cond,
                    equals: v === "true" ? true : v === "false" ? false : v,
                  });
                }}
                placeholder="期望值"
              />
            </div>
          )}
        </div>
      </div>
    );
  }

  if (!selectedNode) return null;

  const arts = selectedNode.artifact_outputs || [];
  const verifications = selectedNode.verification || [];
  const selfLoop = selectedNode.self_loop || { enabled: false, max_iterations: 3, on_exhausted: "human" };

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
        <strong>
          节点属性 · #{selectedNode.id} {isFinallySelected ? "(FINALLY 收尾)" : ""}
        </strong>
        <div style={{ display: "flex", gap: "0.4rem" }}>
          <button className="zf-btn" onClick={onToggleFinally}>
            {isFinallySelected ? "移回主图 (nodes)" : "设为收尾 (finally_nodes)"}
          </button>
          <button className="zf-btn zf-btn-danger" onClick={onDeleteNode}>
            删除节点
          </button>
        </div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(120px, 1fr))", gap: "0.45rem", alignItems: "center" }}>
        <input
          className="zf-input"
          value={selectedNode.title}
          onChange={(e) => onPatchNode({ title: e.target.value })}
          placeholder="节点展示标题"
        />
        <select
          className="zf-select"
          value={selectedNode.join_rule || "all_success"}
          onChange={(e) => onPatchNode({ join_rule: e.target.value as NodeSpec["join_rule"] })}
        >
          <option value="all_success">全前置成功</option>
          <option value="none_failed_min_one_success">至少一路成功</option>
          <option value="any_success">任一前置成功</option>
        </select>
        <input
          className="zf-input"
          list={`reject-targets-${selectedNode.id}`}
          value={selectedNode.reject_to || selectedNode.policy?.reject_to || ""}
          onChange={(e) =>
            onPatchNode({
              reject_to: e.target.value || null,
              policy: { ...selectedNode.policy, reject_to: e.target.value || null },
            })
          }
          placeholder="reject_to 节点"
        />
        <datalist id={`reject-targets-${selectedNode.id}`}>
          {allNodeIds.filter((id) => id !== selectedNode.id).map((id) => (
            <option key={id} value={id} />
          ))}
        </datalist>
        <label style={{ fontSize: "0.78rem", display: "flex", gap: 4, alignItems: "center" }}>
          <input
            type="checkbox"
            checked={selectedNode.enabled !== false}
            onChange={(e) => onPatchNode({ enabled: e.target.checked })}
          />
          启用
        </label>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(110px, 1fr))", gap: "0.45rem" }}>
        <input
          className="zf-input"
          type="number"
          min={0}
          value={selectedNode.policy?.max_retries ?? 0}
          onChange={(e) =>
            onPatchNode({ policy: { ...selectedNode.policy, max_retries: Number(e.target.value) || 0 } })
          }
          placeholder="max_retries"
        />
        <input
          className="zf-input"
          type="number"
          min={0}
          value={selectedNode.policy?.max_reworks ?? 0}
          onChange={(e) =>
            onPatchNode({ policy: { ...selectedNode.policy, max_reworks: Number(e.target.value) || 0 } })
          }
          placeholder="max_reworks"
        />
        <input
          className="zf-input"
          type="number"
          min={0}
          value={selectedNode.policy?.timeout_secs ?? ""}
          onChange={(e) => {
            const v = Number.parseInt(e.target.value, 10);
            onPatchNode({ policy: { ...selectedNode.policy, timeout_secs: Number.isFinite(v) && v > 0 ? v : null } });
          }}
          placeholder="超时秒数"
        />
        <input
          className="zf-input"
          value={selectedNode.skip_condition || ""}
          onChange={(e) => onPatchNode({ skip_condition: e.target.value || null })}
          placeholder="skip_condition 表达式（真则跳过）"
        />
      </div>

      {selectedNode.kind === "agent" && (
        <div style={{ display: "grid", gap: "0.5rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: "0.45rem" }}>
            <select
              className="zf-select"
              value={selectedNode.role_ref || ""}
              onChange={(e) => onPatchNode({ role_ref: e.target.value || null })}
            >
              <option value="">-- 无绑定 Role --</option>
              {roles.map((r) => (
                <option key={r.id} value={r.key}>
                  {r.name} ({r.key})
                </option>
              ))}
            </select>
            <select
              className="zf-select"
              value={selectedNode.harness || "zhuye"}
              onChange={(e) => onPatchNode({ harness: e.target.value })}
            >
              {harnesses.map((h) => (
                <option key={h.id} value={h.id}>
                  {h.display_name}
                </option>
              ))}
            </select>
            <input
              className="zf-input"
              value={selectedNode.model || ""}
              onChange={(e) => onPatchNode({ model: e.target.value || null })}
              placeholder="模型覆盖 e.g. mock / claude-sonnet-4"
            />
          </div>
          <textarea
            className="zf-textarea"
            rows={3}
            value={selectedNode.node_prompt || ""}
            onChange={(e) => onPatchNode({ node_prompt: e.target.value })}
            placeholder="节点提示词（支持 Strict Jinja 变量 {{ var }}）"
          />
          <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap", fontSize: "0.8rem" }}>
            <label style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="checkbox"
                checked={selfLoop.enabled}
                onChange={(e) =>
                  onPatchNode({ self_loop: { ...selfLoop, enabled: e.target.checked } })
                }
              />
              开启验证自纠错闭环 (self_loop)
            </label>
            {selfLoop.enabled && (
              <>
                <input
                  className="zf-input"
                  style={{ width: 95 }}
                  type="number"
                  min={1}
                  value={selfLoop.max_iterations}
                  onChange={(e) =>
                    onPatchNode({
                      self_loop: { ...selfLoop, max_iterations: Math.max(1, Number(e.target.value) || 3) },
                    })
                  }
                />
                <select
                  className="zf-select"
                  style={{ width: 170 }}
                  value={selfLoop.on_exhausted || "human"}
                  onChange={(e) => onPatchNode({ self_loop: { ...selfLoop, on_exhausted: e.target.value } })}
                >
                  <option value="human">耗尽后转人工接管 (human)</option>
                  <option value="fail">耗尽后直接失败 (fail)</option>
                </select>
              </>
            )}
            <button
              className="zf-btn"
              style={{ fontSize: "0.74rem", padding: "0.22rem 0.55rem" }}
              onClick={() =>
                onPatchNode({
                  verification: [...verifications, { name: `gate_${verifications.length + 1}`, commands: ["echo verify"], required: true }],
                })
              }
            >
              + 校验命令门禁
            </button>
          </div>
          {verifications.map((vg, idx) => (
            <div key={idx} style={{ display: "grid", gridTemplateColumns: "130px 1fr auto", gap: "0.4rem" }}>
              <input
                className="zf-input"
                value={vg.name}
                onChange={(e) => {
                  const next = [...verifications];
                  next[idx] = { ...vg, name: e.target.value };
                  onPatchNode({ verification: next });
                }}
              />
              <input
                className="zf-input"
                value={vg.commands.join("; ")}
                onChange={(e) => {
                  const next = [...verifications];
                  next[idx] = { ...vg, commands: e.target.value.split(";").map((s) => s.trim()).filter(Boolean) };
                  onPatchNode({ verification: next });
                }}
                placeholder="分号分隔校验命令"
              />
              <button
                className="zf-btn zf-btn-danger"
                onClick={() => onPatchNode({ verification: verifications.filter((_, i) => i !== idx) })}
              >
                删
              </button>
            </div>
          ))}
        </div>
      )}

      {selectedNode.kind === "task" && (
        <div style={{ display: "grid", gap: "0.45rem" }}>
          <div style={{ display: "grid", gridTemplateColumns: "150px 1fr", gap: "0.45rem" }}>
            <select
              className="zf-select"
              value={selectedNode.executor || "shell"}
              onChange={(e) => onPatchNode({ executor: e.target.value })}
            >
              <option value="shell">shell 脚本</option>
              <option value="git">git 仓库操作</option>
              <option value="http">http Webhook</option>
              <option value="transform">transform 变量加工</option>
              <option value="artifact">artifact 显式收集</option>
            </select>
            {selectedNode.executor === "http" ? (
              <input
                className="zf-input"
                value={String(selectedNode.config?.url || "")}
                onChange={(e) => onPatchNode({ config: { ...selectedNode.config, url: e.target.value } })}
                placeholder="请求 URL e.g. https://..."
              />
            ) : selectedNode.executor === "git" ? (
              <input
                className="zf-input"
                value={String(selectedNode.config?.action || "status")}
                onChange={(e) => onPatchNode({ config: { ...selectedNode.config, action: e.target.value } })}
                placeholder="git action (clone/fetch/pull/push/commit/merge/log/status)"
              />
            ) : (
              <input
                className="zf-input"
                value={String(selectedNode.config?.command || selectedNode.config?.script || "")}
                onChange={(e) => onPatchNode({ config: { ...selectedNode.config, command: e.target.value } })}
                placeholder="Shell 命令（支持 {{ var }}）"
              />
            )}
          </div>
        </div>
      )}

      {selectedNode.kind === "approval" && (
        <textarea
          className="zf-textarea"
          rows={2}
          value={selectedNode.prompt || ""}
          onChange={(e) => onPatchNode({ prompt: e.target.value })}
          placeholder="人工审批确认提示词"
        />
      )}

      <div style={{ display: "grid", gap: "0.35rem", borderTop: "1px solid var(--border-subtle)", paddingTop: "0.45rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <span style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>节点交付产物声明 ({arts.length})</span>
          <button
            className="zf-btn"
            style={{ fontSize: "0.74rem", padding: "0.2rem 0.5rem" }}
            onClick={() =>
              onPatchNode({
                artifact_outputs: [...arts, { name: `doc_${arts.length + 1}`, path: "reports/out.md", media_type: "text/markdown", required: false }],
              })
            }
          >
            + 产物契约
          </button>
        </div>
        {arts.map((art, idx) => (
          <div key={idx} style={{ display: "grid", gridTemplateColumns: "120px 1fr 140px auto auto", gap: "0.35rem", alignItems: "center" }}>
            <input
              className="zf-input"
              value={art.name}
              onChange={(e) => {
                const next = [...arts];
                next[idx] = { ...art, name: e.target.value };
                onPatchNode({ artifact_outputs: next });
              }}
              placeholder="名称"
            />
            <input
              className="zf-input"
              value={art.path}
              onChange={(e) => {
                const next = [...arts];
                next[idx] = { ...art, path: e.target.value };
                onPatchNode({ artifact_outputs: next });
              }}
              placeholder="相对路径 e.g. reports/out.md"
            />
            <input
              className="zf-input"
              value={art.media_type || ""}
              onChange={(e) => {
                const next = [...arts];
                next[idx] = { ...art, media_type: e.target.value || null };
                onPatchNode({ artifact_outputs: next });
              }}
              placeholder="MIME"
            />
            <label style={{ fontSize: "0.74rem", display: "flex", gap: 3 }}>
              <input
                type="checkbox"
                checked={art.required}
                onChange={(e) => {
                  const next = [...arts];
                  next[idx] = { ...art, required: e.target.checked };
                  onPatchNode({ artifact_outputs: next });
                }}
              />
              必需
            </label>
            <button
              className="zf-btn zf-btn-danger"
              style={{ padding: "0.2rem 0.45rem" }}
              onClick={() => onPatchNode({ artifact_outputs: arts.filter((_, i) => i !== idx) })}
            >
              ×
            </button>
          </div>
        ))}
      </div>
    </div>
  );
}
