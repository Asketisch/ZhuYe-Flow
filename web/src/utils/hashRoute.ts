export type TabKey =
  | "workbench"
  | "dashboard"
  | "projects"
  | "issues"
  | "approvals"
  | "studio"
  | "sandboxes"
  | "runs"
  | "markets"
  | "ops"
  | "admin"
  | "account";

export interface ParsedHashRoute {
  tab: TabKey;
  resourceId?: string | null;
}

const VALID_TABS: ReadonlySet<string> = new Set<TabKey>([
  "workbench",
  "dashboard",
  "projects",
  "issues",
  "approvals",
  "studio",
  "sandboxes",
  "runs",
  "markets",
  "ops",
  "admin",
  "account",
]);

export function parseHashRoute(hash: string): ParsedHashRoute | null {
  const clean = hash.replace(/^#\/?/, "").trim();
  if (!clean) return null;
  const parts = clean.split("/").filter(Boolean);
  const candidate = parts[0];
  if (!candidate || !VALID_TABS.has(candidate)) {
    return null;
  }
  return {
    tab: candidate as TabKey,
    resourceId: parts[1] ? decodeURIComponent(parts[1]) : null,
  };
}

export function formatHashRoute(tab: TabKey, resourceId?: string | null): string {
  if (resourceId) {
    return `#/${tab}/${encodeURIComponent(resourceId)}`;
  }
  return `#/${tab}`;
}
