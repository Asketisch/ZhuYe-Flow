export type NavShortcutTarget = "triage" | "issues" | "runs" | "studio" | "approvals";

const SEQUENCE_MAP: Record<string, NavShortcutTarget> = {
  t: "triage",
  i: "issues",
  r: "runs",
  s: "studio",
  a: "approvals",
};

/** 判断当前事件目标是否处于可编辑输入控件内（此时应跳过全局单键/双键快捷键）。 */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (!target || typeof target !== "object") return false;
  const el = target as { tagName?: string; isContentEditable?: boolean; getAttribute?: (k: string) => string | null };
  const tag = (el.tagName || "").toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  if (el.isContentEditable) return true;
  if (el.getAttribute?.("role") === "textbox") return true;
  return false;
}

/** 根据双键导航序列（`g` 后紧跟 `t/i/r/s/a`）解析目标页面。 */
export function resolveGoSequence(secondKey: string): NavShortcutTarget | null {
  return SEQUENCE_MAP[secondKey.toLowerCase()] ?? null;
}
