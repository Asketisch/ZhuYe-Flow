import type {
  InputFieldSpec,
  InputFieldType,
  NodeInputSpec,
  NodeInteractionSpec,
  NodeSpec,
} from "../types/flow";
import { IconPlus, IconTrash } from "./ui/Icons";

interface Props {
  node: NodeSpec;
  predecessorIds: string[];
  onPatchNode: (patch: Partial<NodeSpec>) => void;
}

const FIELD_TYPES: Array<{ value: InputFieldType; label: string }> = [
  { value: "text", label: "text (单行文本)" },
  { value: "textarea", label: "textarea (多行文本)" },
  { value: "number", label: "number (数字)" },
  { value: "boolean", label: "boolean (开关)" },
  { value: "select", label: "select (单选)" },
  { value: "multi_select", label: "multi_select (多选)" },
  { value: "json", label: "json (JSON 对象)" },
  { value: "secret", label: "secret (密钥脱敏)" },
];

function InputSpecSection({
  title,
  value,
  onChange,
}: {
  title: string;
  value: NodeInputSpec | null | undefined;
  onChange: (next: NodeInputSpec | null) => void;
}) {
  const enabled = Boolean(value);
  const fields = value?.fields || [];

  const update = (patch: Partial<NodeInputSpec>) => {
    onChange({
      prompt: value?.prompt ?? "",
      fields: value?.fields ?? [],
      assignee_roles: value?.assignee_roles ?? [],
      assignee_users: value?.assignee_users ?? [],
      ...patch,
    });
  };

  const patchField = (idx: number, patch: Partial<InputFieldSpec>) => {
    const nextFields = fields.map((f, i) => (i === idx ? { ...f, ...patch } : f));
    update({ fields: nextFields });
  };

  return (
    <div style={{ padding: "0.65rem", borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: "0.55rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
        <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem", fontWeight: 600 }}>
          <input
            type="checkbox"
            checked={enabled}
            onChange={(e) =>
              onChange(
                e.target.checked
                  ? {
                      prompt: "请补充该节点的输入参数后继续",
                      fields: [
                        {
                          name: "decision_note",
                          label: "说明 / 备注",
                          field_type: "text",
                          required: true,
                          promote_to_var: false,
                        },
                      ],
                    }
                  : null,
              )
            }
          />
          {title}
        </label>
        {enabled && (
          <button
            className="zf-btn"
            type="button"
            style={{ fontSize: "0.74rem", padding: "3px 8px" }}
            onClick={() =>
              update({
                fields: [
                  ...fields,
                  {
                    name: `param_${fields.length + 1}`,
                    label: `输入参数 ${fields.length + 1}`,
                    field_type: "text",
                    required: false,
                  },
                ],
              })
            }
          >
            <IconPlus size={12} /> 添加字段
          </button>
        )}
      </div>

      {enabled && value && (
        <div style={{ display: "grid", gap: "0.5rem" }}>
          <input
            className="zf-input"
            placeholder="提示语 (prompt)，支持告知操作人需要填写的内容"
            value={value.prompt || ""}
            onChange={(e) => update({ prompt: e.target.value })}
          />
          <input
            className="zf-input"
            placeholder="指定处理角色（英文逗号分隔，留空表示所有有权限成员）"
            value={(value.assignee_roles || []).join(",")}
            onChange={(e) =>
              update({
                assignee_roles: e.target.value
                  .split(",")
                  .map((s) => s.trim())
                  .filter(Boolean),
              })
            }
          />

          {fields.map((field, idx) => (
            <div
              key={`${idx}-${field.name}`}
              style={{
                padding: "0.5rem",
                borderRadius: 6,
                border: "1px solid var(--border-subtle)",
                background: "var(--bg-surface)",
                display: "grid",
                gap: 6,
              }}
            >
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: 6, alignItems: "center" }}>
                <input
                  className="zf-input"
                  placeholder="字段名 (snake_case)"
                  value={field.name}
                  onChange={(e) => patchField(idx, { name: e.target.value })}
                />
                <input
                  className="zf-input"
                  placeholder="显示标题 (label)"
                  value={field.label}
                  onChange={(e) => patchField(idx, { label: e.target.value })}
                />
                <select
                  className="zf-select"
                  value={field.field_type}
                  onChange={(e) => patchField(idx, { field_type: e.target.value as InputFieldType })}
                >
                  {FIELD_TYPES.map((ft) => (
                    <option key={ft.value} value={ft.value}>
                      {ft.label}
                    </option>
                  ))}
                </select>
                <button
                  className="zf-btn zf-btn-danger"
                  type="button"
                  style={{ padding: "4px 6px" }}
                  onClick={() => update({ fields: fields.filter((_, i) => i !== idx) })}
                >
                  <IconTrash size={12} />
                </button>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr auto auto", gap: 8, alignItems: "center" }}>
                {(field.field_type === "select" || field.field_type === "multi_select") ? (
                  <input
                    className="zf-input"
                    placeholder="候选项，用英文逗号分隔 (a,b,c)"
                    value={(field.options || []).join(",")}
                    onChange={(e) =>
                      patchField(idx, {
                        options: e.target.value
                          .split(",")
                          .map((s) => s.trim())
                          .filter(Boolean),
                      })
                    }
                  />
                ) : (
                  <input
                    className="zf-input"
                    placeholder="占位提示 / 默认值说明 (placeholder)"
                    value={field.placeholder || ""}
                    onChange={(e) => patchField(idx, { placeholder: e.target.value || null })}
                  />
                )}
                <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: "0.74rem", whiteSpace: "nowrap" }}>
                  <input
                    type="checkbox"
                    checked={Boolean(field.promote_to_var)}
                    onChange={(e) => patchField(idx, { promote_to_var: e.target.checked })}
                  />
                  提升为全局变量
                </label>
                <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: "0.74rem", whiteSpace: "nowrap" }}>
                  <input
                    type="checkbox"
                    checked={Boolean(field.required)}
                    onChange={(e) => patchField(idx, { required: e.target.checked })}
                  />
                  必填
                </label>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** 节点交互配置面板：执行前/后暂停断点、结构化等待输入表单与允许回跳的前置节点白名单 */
export function InteractionSpecEditor({ node, predecessorIds, onPatchNode }: Props) {
  const interaction: NodeInteractionSpec = node.interaction || {};
  const allowedTargets = node.policy?.allowed_jump_targets || [];

  const updateInteraction = (patch: Partial<NodeInteractionSpec>) => {
    const next: NodeInteractionSpec = { ...interaction, ...patch };
    const isEmpty =
      !next.pause_before && !next.pause_after && !next.before_input && !next.after_input;
    onPatchNode({ interaction: isEmpty ? null : next });
  };

  const toggleAllowedTarget = (targetId: string) => {
    const exists = allowedTargets.includes(targetId);
    const next = exists
      ? allowedTargets.filter((id) => id !== targetId)
      : [...allowedTargets, targetId];
    onPatchNode({
      policy: {
        ...(node.policy || {}),
        allowed_jump_targets: next,
      },
    });
  };

  return (
    <div style={{ display: "grid", gap: "0.65rem" }}>
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.55rem" }}>
        <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem", padding: "0.5rem 0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
          <input
            type="checkbox"
            checked={Boolean(interaction.pause_before)}
            onChange={(e) => updateInteraction({ pause_before: e.target.checked })}
          />
          <span>执行前暂停断点 (pause_before)</span>
        </label>
        <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: "0.8rem", padding: "0.5rem 0.65rem", borderRadius: 8, background: "var(--bg-subtle)" }}>
          <input
            type="checkbox"
            checked={Boolean(interaction.pause_after)}
            onChange={(e) => updateInteraction({ pause_after: e.target.checked })}
          />
          <span>完成后暂停断点 (pause_after)</span>
        </label>
      </div>

      <InputSpecSection
        title="执行前等待人工输入表单 (before_input)"
        value={interaction.before_input}
        onChange={(before_input) => updateInteraction({ before_input })}
      />

      <InputSpecSection
        title="完成后人工确认与输入表单 (after_input)"
        value={interaction.after_input}
        onChange={(after_input) => updateInteraction({ after_input })}
      />

      <div style={{ padding: "0.6rem 0.7rem", borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: 6 }}>
        <div style={{ fontSize: "0.78rem", fontWeight: 600 }}>
          自动门禁 / Agent 返工允许回跳的前置节点 (allowed_jump_targets)
        </div>
        <div style={{ fontSize: "0.73rem", color: "var(--text-secondary)" }}>
          留空时仅允许跳转到预设的 <code>reject_to</code>；人工操作可随时跳转到任意拓扑前置节点。
        </div>
        {predecessorIds.length === 0 ? (
          <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
            当前节点为起始节点，无前置节点可选。
          </div>
        ) : (
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            {predecessorIds.map((pid) => {
              const active = allowedTargets.includes(pid);
              return (
                <button
                  key={pid}
                  type="button"
                  className={active ? "zf-btn zf-btn-primary" : "zf-btn"}
                  style={{ fontSize: "0.74rem", padding: "3px 9px" }}
                  onClick={() => toggleAllowedTarget(pid)}
                >
                  {active ? "✓ " : ""}
                  {pid}
                </button>
              );
            })}
          </div>
        )}
      </div>

      <div style={{ fontSize: "0.73rem", color: "var(--text-secondary)" }}>
        模板引用提示：节点输入表单值可通过 <code>{"{{ human_input.<field> }}"}</code> 与{" "}
        <code>{"{{ nodes." + node.id + ".inputs.<field> }}"}</code> 读取；勾选 <code>promote_to_var</code> 的字段会同步写入顶层变量 <code>{"{{ <field> }}"}</code>。
      </div>
    </div>
  );
}
