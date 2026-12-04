import type {
  AgentRoleRow,
  AgentRoleSpec,
  ApprovalRecord,
  ArtifactRecord,
  CredentialSummary,
  HarnessDescriptor,
  NodeRunRecord,
  PreflightReport,
  ProjectMember,
  ProjectRecord,
  RunEventRecord,
  RunRecord,
  UserInfo,
  WorkflowIr,
  WorkflowRecord,
} from "../types/flow";

const TOKEN_KEY = "zf_access_token";
const REFRESH_KEY = "zf_refresh_token";

export function getStoredToken(): string | null {
  return typeof localStorage !== "undefined" ? localStorage.getItem(TOKEN_KEY) : null;
}

export function setStoredSession(access: string, refresh: string) {
  localStorage.setItem(TOKEN_KEY, access);
  localStorage.setItem(REFRESH_KEY, refresh);
}

export function clearStoredSession() {
  localStorage.removeItem(TOKEN_KEY);
  localStorage.removeItem(REFRESH_KEY);
}

async function apiFetch<T>(path: string, init: RequestInit = {}): Promise<T> {
  const token = getStoredToken();
  const headers = new Headers(init.headers);
  if (!headers.has("Content-Type") && init.body) {
    headers.set("Content-Type", "application/json");
  }
  if (token) {
    headers.set("Authorization", `Bearer ${token}`);
  }
  const resp = await fetch(`/api/v1${path}`, { ...init, headers });
  if (resp.status === 401 && typeof localStorage !== "undefined") {
    const rt = localStorage.getItem(REFRESH_KEY);
    if (rt && !path.startsWith("/auth/")) {
      const rResp = await fetch("/api/v1/auth/refresh", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ refresh_token: rt }),
      });
      if (rResp.ok) {
        const pair = (await rResp.json()) as { access_token: string; refresh_token: string };
        setStoredSession(pair.access_token, pair.refresh_token);
        headers.set("Authorization", `Bearer ${pair.access_token}`);
        const retry = await fetch(`/api/v1${path}`, { ...init, headers });
        if (!retry.ok) {
          const err = await retry.json().catch(() => ({ error: retry.statusText }));
          throw new Error(err.error || retry.statusText);
        }
        return retry.json() as Promise<T>;
      }
      clearStoredSession();
    }
  }
  if (!resp.ok) {
    const err = await resp.json().catch(() => ({ error: resp.statusText }));
    throw new Error(err.error || resp.statusText);
  }
  return resp.json() as Promise<T>;
}

export const flowApi = {
  register: (email: string, display_name: string, password: string) =>
    apiFetch<{ access_token: string; refresh_token: string; user: UserInfo }>("/auth/register", {
      method: "POST",
      body: JSON.stringify({ email, display_name, password }),
    }),
  login: (email: string, password: string) =>
    apiFetch<{ access_token: string; refresh_token: string; user: UserInfo }>("/auth/login", {
      method: "POST",
      body: JSON.stringify({ email, password }),
    }),
  me: () => apiFetch<UserInfo>("/auth/me"),
  listProjects: () => apiFetch<{ items: ProjectRecord[] }>("/projects"),
  createProject: (slug: string, name: string, description = "") =>
    apiFetch<ProjectRecord>("/projects", {
      method: "POST",
      body: JSON.stringify({ slug, name, description }),
    }),
  listMembers: (projectId: string) =>
    apiFetch<{ items: ProjectMember[] }>(`/projects/${projectId}/members`),
  upsertMember: (projectId: string, email: string, role: string) =>
    apiFetch<{ ok: boolean }>(`/projects/${projectId}/members`, {
      method: "PUT",
      body: JSON.stringify({ email, role }),
    }),
  listCredentials: (projectId?: string) =>
    apiFetch<{ items: CredentialSummary[] }>(
      `/credentials${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createCredential: (payload: {
    scope: string;
    project_id?: string | null;
    name: string;
    secret_value: string;
  }) =>
    apiFetch<CredentialSummary>("/credentials", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteCredential: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/credentials/${id}`, { method: "DELETE" }),
  listHarnesses: () => apiFetch<{ items: HarnessDescriptor[] }>("/harnesses"),
  listRoles: (projectId?: string) =>
    apiFetch<{ items: AgentRoleRow[] }>(`/roles${projectId ? `?project_id=${projectId}` : ""}`),
  saveRole: (project_id: string | null, spec: AgentRoleSpec) =>
    apiFetch<AgentRoleRow>("/roles", {
      method: "POST",
      body: JSON.stringify({ project_id, spec }),
    }),
  listWorkflows: (projectId?: string) =>
    apiFetch<{ items: WorkflowRecord[] }>(
      `/workflows${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  saveWorkflow: (payload: {
    project_id?: string | null;
    source_toml?: string;
    ir?: WorkflowIr;
    publish: boolean;
  }) =>
    apiFetch<WorkflowRecord>("/workflows", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  validateWorkflow: (payload: {
    project_id?: string | null;
    source_toml?: string;
    ir?: WorkflowIr;
  }) =>
    apiFetch<{
      valid: boolean;
      canonical_toml: string;
      resolved_ir: WorkflowIr;
      preflight: PreflightReport;
    }>("/workflows/validate", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  cloneWorkflow: (id: string, target_project_id: string, as_extends = true) =>
    apiFetch<WorkflowRecord>(`/workflows/${id}/clone`, {
      method: "POST",
      body: JSON.stringify({ target_project_id, as_extends }),
    }),
  triggerRun: (workflowId: string, inputs: Record<string, unknown> = {}) =>
    apiFetch<RunRecord>(`/workflows/${workflowId}/runs`, {
      method: "POST",
      body: JSON.stringify({ inputs }),
    }),
  listRuns: (projectId?: string) =>
    apiFetch<{ items: RunRecord[] }>(`/runs${projectId ? `?project_id=${projectId}` : ""}`),
  getRunDetail: (runId: string) =>
    apiFetch<{
      run: RunRecord;
      node_runs: NodeRunRecord[];
      artifacts: ArtifactRecord[];
      approvals: ApprovalRecord[];
    }>(`/runs/${runId}`),
  controlRun: (runId: string, action: "pause" | "resume" | "cancel" | "rerun") =>
    apiFetch<unknown>(`/runs/${runId}/${action}`, { method: "POST" }),
  listEvents: (runId: string, afterSeq = 0) =>
    apiFetch<{ items: RunEventRecord[] }>(`/runs/${runId}/events?format=json&after_seq=${afterSeq}`),
  eventStreamUrl: (runId: string) => {
    const token = getStoredToken() || "";
    return `/api/v1/runs/${runId}/events?token=${encodeURIComponent(token)}`;
  },
  artifactDownloadUrl: (artifactId: string) => {
    const token = getStoredToken() || "";
    return `/api/v1/artifacts/${artifactId}/download?token=${encodeURIComponent(token)}`;
  },
  listApprovals: (onlyPending = true) =>
    apiFetch<{ items: ApprovalRecord[] }>(`/approvals?only_pending=${onlyPending}`),
  decideApproval: (
    id: string,
    payload: { decision: "approve" | "guide" | "reject"; feedback?: string; reject_to?: string; lock_version: number },
  ) =>
    apiFetch<ApprovalRecord>(`/approvals/${id}/decide`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  listWebhooks: (projectId: string) =>
    apiFetch<{ items: Array<{ id: string; name: string; workflow_id: string; enabled: boolean }> }>(
      `/projects/${projectId}/webhooks`,
    ),
  createWebhook: (projectId: string, workflow_id: string, name: string) =>
    apiFetch<{ secret: string; webhook: { id: string; name: string } }>(
      `/projects/${projectId}/webhooks`,
      { method: "POST", body: JSON.stringify({ workflow_id, name }) },
    ),
  listSchedules: (projectId: string) =>
    apiFetch<{ items: Array<{ id: string; name: string; cron_expr: string; next_run_at?: string }> }>(
      `/projects/${projectId}/schedules`,
    ),
  createSchedule: (projectId: string, workflow_id: string, name: string, cron_expr: string) =>
    apiFetch<unknown>(`/projects/${projectId}/schedules`, {
      method: "POST",
      body: JSON.stringify({ workflow_id, name, cron_expr }),
    }),
  listAuditLogs: (projectId?: string) =>
    apiFetch<{ items: Array<{ id: string; action: string; resource_type: string; created_at: string; detail: unknown }> }>(
      `/audit-logs${projectId ? `?project_id=${projectId}` : ""}`,
    ),
};
