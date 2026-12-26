import type { NodeSpec, WorkflowIr } from "../types/flow";
import { computePredecessorIds } from "./dagControls";

export interface VariableRefOption {
  /** 可直接插入模板的表达式，如 `{{ nodes.plan.summary }}` */
  expression: string;
  /** 不含花括号的路径，如 `nodes.plan.summary` */
  path: string;
  label: string;
  group: string;
  valueType: "string" | "number" | "boolean" | "object" | "array" | "artifact";
  description?: string;
}

/** 根据节点类型预热静态输出字段 Schema（即使上游尚未运行也能提供变量提示）。 */
export function inferNodeOutputFields(
  node: NodeSpec,
): Array<{ field: string; type: VariableRefOption["valueType"]; desc: string }> {
  const fields: Array<{ field: string; type: VariableRefOption["valueType"]; desc: string }> = [];
  if (node.kind === "task") {
    const ex = node.executor || "shell";
    if (ex === "shell") {
      fields.push(
        { field: "stdout", type: "string", desc: "命令标准输出" },
        { field: "stderr", type: "string", desc: "命令错误输出" },
        { field: "exit_code", type: "number", desc: "进程退出码" },
      );
    } else if (ex === "http") {
      fields.push(
        { field: "status", type: "number", desc: "HTTP 响应状态码" },
        { field: "body", type: "object", desc: "解析后的响应体" },
        { field: "headers", type: "object", desc: "响应头" },
      );
    } else if (ex === "git") {
      fields.push(
        { field: "branch", type: "string", desc: "当前分支" },
        { field: "head_sha", type: "string", desc: "提交 SHA" },
        { field: "stdout", type: "string", desc: "Git 输出摘要" },
      );
    } else {
      fields.push({ field: "result", type: "object", desc: "任务结构化结果" });
    }
  } else if (node.kind === "agent") {
    fields.push(
      { field: "final_output", type: "string", desc: "Agent 最终输出正文" },
      { field: "summary", type: "string", desc: "门禁摘要" },
      { field: "route", type: "array", desc: "路由标签列表" },
    );
  } else if (node.kind === "approval") {
    fields.push(
      { field: "feedback", type: "string", desc: "审批人反馈说明" },
      { field: "human_input", type: "object", desc: "结构化提交表单" },
    );
  } else if (node.kind === "sub_flow") {
    fields.push(
      { field: "child_run_id", type: "string", desc: "子运行 ID" },
      { field: "child_status", type: "string", desc: "子运行终态" },
      { field: "child_variables", type: "object", desc: "子运行变量导出" },
    );
  }
  for (const art of node.artifact_outputs ?? []) {
    if (art.name.trim()) {
      fields.push({
        field: `artifacts.${art.name.trim()}`,
        type: "artifact",
        desc: `契约产物路径：${art.path}`,
      });
    }
  }
  return fields;
}

/**
 * 收集目标节点在当前 DAG 中可安全引用的全部前置变量（输入、默认变量、前置节点输出与提升变量）。
 */
export function collectAvailableVariables(
  ir: WorkflowIr,
  currentNodeId: string,
): VariableRefOption[] {
  const opts: VariableRefOption[] = [
    { expression: "{{ task_title }}", path: "task_title", label: "工作项标题", group: "运行输入", valueType: "string", description: "从需求看板派发时自动注入" },
    { expression: "{{ task_description }}", path: "task_description", label: "工作项描述", group: "运行输入", valueType: "string", description: "从需求看板派发时自动注入" },
    { expression: "{{ issue_seq }}", path: "issue_seq", label: "工作项编号", group: "运行输入", valueType: "number", description: "需求 seq_num" },
  ];

  for (const key of Object.keys(ir.defaults ?? {})) {
    opts.push({
      expression: `{{ ${key} }}`,
      path: key,
      label: key,
      group: "默认变量",
      valueType: typeof ir.defaults[key] === "number" ? "number" : typeof ir.defaults[key] === "boolean" ? "boolean" : "string",
    });
  }

  const { predecessors } = computePredecessorIds(ir, currentNodeId, false);
  const nodeMap = new Map(ir.nodes.map((n) => [n.id, n]));

  for (const pid of predecessors) {
    const pNode = nodeMap.get(pid);
    if (!pNode) continue;
    const grp = `上游节点 · ${pNode.title || pid} (#${pid})`;
    for (const f of inferNodeOutputFields(pNode)) {
      const path = `nodes.${pid}.${f.field}`;
      opts.push({
        expression: `{{ ${path} }}`,
        path,
        label: f.field,
        group: grp,
        valueType: f.type,
        description: f.desc,
      });
    }
    for (const varKey of Object.keys(pNode.inject_variables ?? {})) {
      opts.push({
        expression: `{{ ${varKey} }}`,
        path: varKey,
        label: varKey,
        group: `${grp}（已提升变量）`,
        valueType: "object",
      });
    }
  }

  return opts;
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** 将单个文本中的 `nodes.<oldId>` 引用按完整标识符边界原子替换为 `nodes.<newId>`。 */
export function rewriteNodeRefsInString(
  text: string,
  oldId: string,
  newId: string,
): { text: string; count: number } {
  if (!oldId || oldId === newId || !text.includes("nodes.")) {
    return { text, count: 0 };
  }
  const re = new RegExp(`(?<![A-Za-z0-9_])nodes\\.${escapeRegExp(oldId)}(?![A-Za-z0-9_-])`, "g");
  let count = 0;
  const next = text.replace(re, () => {
    count += 1;
    return `nodes.${newId}`;
  });
  return { text: next, count };
}

function rewriteJsonValue(
  val: unknown,
  oldId: string,
  newId: string,
): { value: unknown; count: number } {
  if (typeof val === "string") {
    const r = rewriteNodeRefsInString(val, oldId, newId);
    return { value: r.text, count: r.count };
  }
  if (Array.isArray(val)) {
    let total = 0;
    const arr = val.map((item) => {
      const r = rewriteJsonValue(item, oldId, newId);
      total += r.count;
      return r.value;
    });
    return { value: arr, count: total };
  }
  if (val && typeof val === "object") {
    let total = 0;
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(val)) {
      const r = rewriteJsonValue(v, oldId, newId);
      total += r.count;
      out[k] = r.value;
    }
    return { value: out, count: total };
  }
  return { value: val, count: 0 };
}

/**
 * 原子重命名工作流节点 ID：同步更新边、reject_to、allowed_jump_targets、
 * 以及所有节点 Prompt / config / inject_variables / skip_condition 中的 `nodes.<id>` 模板引用。
 */
export function renameNodeIdAtomically(
  ir: WorkflowIr,
  oldId: string,
  newId: string,
): { ir: WorkflowIr; refRewriteCount: number } {
  let refRewriteCount = 0;
  const mapNode = (n: NodeSpec): NodeSpec => {
    const id = n.id === oldId ? newId : n.id;
    let node_prompt = n.node_prompt;
    if (typeof node_prompt === "string") {
      const r = rewriteNodeRefsInString(node_prompt, oldId, newId);
      node_prompt = r.text;
      refRewriteCount += r.count;
    }
    let skip_condition = n.skip_condition;
    if (typeof skip_condition === "string") {
      const r = rewriteNodeRefsInString(skip_condition, oldId, newId);
      skip_condition = r.text;
      refRewriteCount += r.count;
    }
    const cfgRes = rewriteJsonValue(n.config ?? {}, oldId, newId);
    refRewriteCount += cfgRes.count;
    const injRes = rewriteJsonValue(n.inject_variables ?? {}, oldId, newId);
    refRewriteCount += injRes.count;

    const reject_to = n.reject_to === oldId ? newId : n.reject_to;
    const policy = n.policy
      ? {
          ...n.policy,
          reject_to: n.policy.reject_to === oldId ? newId : n.policy.reject_to,
          allowed_jump_targets: n.policy.allowed_jump_targets?.map((t) =>
            t === oldId ? newId : t,
          ),
        }
      : n.policy;

    return {
      ...n,
      id,
      node_prompt,
      skip_condition,
      config: cfgRes.value as Record<string, unknown>,
      inject_variables: injRes.value as Record<string, unknown>,
      reject_to,
      policy,
    };
  };

  const nextIr: WorkflowIr = {
    ...ir,
    nodes: ir.nodes.map(mapNode),
    finally_nodes: ir.finally_nodes.map(mapNode),
    edges: ir.edges.map((e) => ({
      ...e,
      source: e.source === oldId ? newId : e.source,
      target: e.target === oldId ? newId : e.target,
    })),
  };

  return { ir: nextIr, refRewriteCount };
}
