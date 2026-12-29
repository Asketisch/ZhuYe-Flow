import type { WorkflowPackage } from "../types/flowExt";

/** 将 UTC ISO 时间串转换为 `<input type="datetime-local">` 所需的本地时间字符串。 */
export function isoToDateTimeLocal(iso?: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 将 `<input type="datetime-local">` 值转换为 UTC ISO 字符串；空值返回 `null`。 */
export function dateTimeLocalToIso(localVal: string): string | null {
  const trimmed = localVal.trim();
  if (!trimmed) return null;
  const d = new Date(trimmed);
  if (Number.isNaN(d.getTime())) return null;
  return d.toISOString();
}

/** 解析并做基础结构校验，确认粘贴/上传的 JSON 符合 `.ifpkg` 包最小契约。 */
export function parseWorkflowPackageJson(raw: string): WorkflowPackage | null {
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return null;
    const obj = parsed as Record<string, unknown>;
    if (!obj.manifest || typeof obj.manifest !== "object") return null;
    if (typeof obj.canonical_toml !== "string") return null;
    const manifest = obj.manifest as Record<string, unknown>;
    if (typeof manifest.workflow_key !== "string" || typeof manifest.sha256 !== "string") {
      return null;
    }
    return parsed as WorkflowPackage;
  } catch {
    return null;
  }
}

/** 客户端轻量检查 `check_script` 纯文件名格式（最终仍以后端严格校验为准）。 */
export function isValidBareScriptName(name: string): boolean {
  const trimmed = name.trim();
  if (!trimmed) return true;
  if (trimmed.includes("/") || trimmed.includes("\\") || trimmed.includes("..")) return false;
  if (/\s/.test(trimmed)) return false;
  return /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(trimmed);
}
