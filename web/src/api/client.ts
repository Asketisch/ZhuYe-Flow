import type {
  AgentRoleRow,
  AgentRoleSpec,
  AnalyticsOverview,
  ApprovalRecord,
  ArtifactRecord,
  CredentialSummary,
  HarnessDescriptor,
  IssueCommentRecord,
  IssueRecord,
  McpServerRecord,
  NodeRunRecord,
  PreflightReport,
  ProjectMember,
  ProjectRecord,
  RepositoryRecord,
  RoleRevisionRecord,
  RuleRecord,
  RuleSpec,
  RunEventRecord,
  RunRecord,
  SandboxRecord,
  ScheduleRecord,
  SkillRecord,
  SkillSpec,
  UserInfo,
  WebhookRecord,
  WorkflowIr,
  WorkflowMetricRow,
  WorkflowRecord,
  WorkflowRevisionRecord,
  WorkspaceDiffSummary,
  WorkspaceExecResult,
  WorkspaceFileContent,
  WorkspaceGitLogCommit,
  WorkspaceSearchHit,
  WorkspaceTreeEntry,
} from "../types/flow";

// Web 会话已切换为后端签发的 HttpOnly Cookie，严禁在 localStorage 存放访问或刷新令牌。
export function getStoredToken(): string | null {
  return null;
}

export function setStoredSession(_access: string, _refresh: string) {
  // 会话令牌由控制面 Set-Cookie (HttpOnly; SameSite=Lax) 托管。
}

export function getStoredRefreshToken(): string | null {
  return null;
}

export function clearStoredSession() {
  // 退出登录由 /api/v1/auth/logout 清除服务端会话与 HttpOnly Cookie。
}

export async function fetchSseStream(
  path: string,
  opts: {
    onEvent: (eventName: string, data: unknown) => void;
    onError?: (err: Error) => void;
    signal?: AbortSignal;
    maxRetries?: number;
  },
) {
  const maxRetries = opts.maxRetries ?? 3;
  const openStream = async (): Promise<Response> => {
    const headers = new Headers({ Accept: "text/event-stream" });
    const resp = await fetch(`/api/v1${path}`, {
      headers,
      credentials: "same-origin",
      signal: opts.signal,
    });
    if (resp.status === 401 && !path.startsWith("/auth/")) {
      const rResp = await fetch("/api/v1/auth/refresh", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        credentials: "same-origin",
        body: JSON.stringify({}),
        signal: opts.signal,
      });
      if (rResp.ok) {
        return fetch(`/api/v1${path}`, {
          headers,
          credentials: "same-origin",
          signal: opts.signal,
        });
      }
    }
    return resp;
  };

  for (let attempt = 0; attempt <= maxRetries; attempt++) {
    if (opts.signal?.aborted) return;
    try {
      const resp = await openStream();
      if (!resp.ok || !resp.body) {
        const fatal = resp.status === 401 || resp.status === 403 || resp.status === 404;
        const err = new Error(`SSE stream failed (${resp.status})`);
        if (fatal || attempt >= maxRetries) {
          throw err;
        }
        await new Promise((r) => window.setTimeout(r, Math.min(8000, 1000 * 2 ** attempt)));
        continue;
      }
      const reader = resp.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";
      let eventName = "message";
      let dataLines: string[] = [];

      const dispatch = () => {
        if (dataLines.length === 0) {
          eventName = "message";
          return;
        }
        const raw = dataLines.join("\n");
        dataLines = [];
        let parsed: unknown = raw;
        try {
          parsed = JSON.parse(raw);
        } catch {
          // 保留纯文本事件负载
        }
        opts.onEvent(eventName || "message", parsed);
        eventName = "message";
      };

      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split(/\r?\n/);
        buffer = lines.pop() ?? "";
        for (const line of lines) {
          if (line === "") {
            dispatch();
          } else if (line.startsWith("event:")) {
            eventName = line.slice(6).trim();
          } else if (line.startsWith("data:")) {
            dataLines.push(line.slice(5).trimStart());
          }
        }
      }
      dispatch();
      return;
    } catch (err) {
      if (opts.signal?.aborted) return;
      if (attempt < maxRetries) {
        await new Promise((r) => window.setTimeout(r, Math.min(8000, 1000 * 2 ** attempt)));
        continue;
      }
      opts.onError?.(err instanceof Error ? err : new Error(String(err)));
    }
  }
}

async function apiFetchRaw(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers);
  if (!headers.has("Content-Type") && init.body) {
    headers.set("Content-Type", "application/json");
  }
  const resp = await fetch(`/api/v1${path}`, {
    ...init,
    headers,
    credentials: "same-origin",
  });
  if (resp.status === 401 && !path.startsWith("/auth/")) {
    const rResp = await fetch("/api/v1/auth/refresh", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "same-origin",
      body: JSON.stringify({}),
    });
    if (rResp.ok) {
      const retry = await fetch(`/api/v1${path}`, {
        ...init,
        headers,
        credentials: "same-origin",
      });
      if (!retry.ok) {
        const err = await retry.json().catch(() => ({ error: retry.statusText }));
        throw new Error(err.error || retry.statusText);
      }
      return retry;
    }
  }
  if (!resp.ok) {
    const err = await resp.json().catch(() => ({ error: resp.statusText }));
    throw new Error(err.error || resp.statusText);
  }
  return resp;
}

export async function apiFetch<T>(path: string, init: RequestInit = {}): Promise<T> {
  const resp = await apiFetchRaw(path, init);
  return resp.json() as Promise<T>;
}

/** 允许特定非 2xx 状态码（如安全模式探针 503）正常解析 JSON 响应体，统一复用 401 刷新逻辑。 */
export async function apiFetchAllowStatus<T>(
  path: string,
  allowStatuses: number[],
  init: RequestInit = {},
): Promise<T> {
  const headers = new Headers(init.headers);
  if (!headers.has("Content-Type") && init.body) {
    headers.set("Content-Type", "application/json");
  }
  let resp = await fetch(`/api/v1${path}`, {
    ...init,
    headers,
    credentials: "same-origin",
  });
  if (resp.status === 401 && !path.startsWith("/auth/")) {
    const rResp = await fetch("/api/v1/auth/refresh", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "same-origin",
      body: JSON.stringify({}),
    });
    if (rResp.ok) {
      resp = await fetch(`/api/v1${path}`, {
        ...init,
        headers,
        credentials: "same-origin",
      });
    }
  }
  if (!resp.ok && !allowStatuses.includes(resp.status)) {
    const err = await resp.json().catch(() => ({ error: resp.statusText }));
    throw new Error(err.error || resp.statusText);
  }
  return resp.json() as Promise<T>;
}

/** 复用统一 401 刷新逻辑读取纯文本响应（如产物预览）。 */
export async function apiFetchText(path: string, init: RequestInit = {}): Promise<string> {
  const resp = await apiFetchRaw(path, init);
  return resp.text();
}

/** 复用统一 401 刷新逻辑下载二进制 Blob（如日志导出）。 */
export async function apiFetchBlob(path: string, init: RequestInit = {}): Promise<Blob> {
  const resp = await apiFetchRaw(path, init);
  return resp.blob();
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
  logout: async () => {
    try {
      await apiFetch<unknown>("/auth/logout", {
        method: "POST",
        body: JSON.stringify({}),
      });
    } finally {
      clearStoredSession();
    }
  },
  listProjects: (opts?: { include_archived?: boolean; discover?: boolean }) => {
    const params = new URLSearchParams();
    if (opts?.include_archived) params.set("include_archived", "true");
    if (opts?.discover) params.set("discover", "true");
    const q = params.toString();
    return apiFetch<{ items: ProjectRecord[] }>(`/projects${q ? `?${q}` : ""}`);
  },
  getProject: (id: string) => apiFetch<ProjectRecord>(`/projects/${id}`),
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
  removeMember: (projectId: string, userId: string) =>
    apiFetch<{ removed: boolean }>(`/projects/${projectId}/members/${userId}`, {
      method: "DELETE",
    }),
  listCredentials: (projectId?: string) =>
    apiFetch<{ items: CredentialSummary[] }>(
      `/credentials${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createCredential: (payload: {
    scope: string;
    project_id?: string | null;
    name: string;
    kind?: string;
    secret_value: string;
  }) =>
    apiFetch<CredentialSummary>("/credentials", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteCredential: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/credentials/${id}`, { method: "DELETE" }),

  listHarnesses: (projectId?: string) =>
    apiFetch<{ items: HarnessDescriptor[] }>(
      `/harnesses${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`,
    ),
  probeHarness: (harness_id: string, sandbox_id?: string | null, project_id?: string | null) =>
    apiFetch<{
      harness_id: string;
      available: boolean;
      in_process?: boolean;
      binary?: string | null;
      version?: string | null;
      error?: string | null;
      required_env_keys?: string[];
    }>("/harnesses/probe", {
      method: "POST",
      body: JSON.stringify({
        harness_id,
        sandbox_id: sandbox_id || null,
        project_id: project_id || null,
      }),
    }),

  // Roles + revisions
  listRoles: (projectId?: string) =>
    apiFetch<{ items: AgentRoleRow[] }>(`/roles${projectId ? `?project_id=${projectId}` : ""}`),
  saveRole: (project_id: string | null, spec: AgentRoleSpec) =>
    apiFetch<AgentRoleRow>("/roles", {
      method: "POST",
      body: JSON.stringify({ project_id, spec }),
    }),
  deleteRole: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/roles/${id}`, { method: "DELETE" }),
  listRoleRevisions: (id: string) =>
    apiFetch<{ items: RoleRevisionRecord[] }>(`/roles/${id}/revisions`),
  restoreRoleRevision: (id: string, rev: number) =>
    apiFetch<AgentRoleRow>(`/roles/${id}/revisions/${rev}/restore`, { method: "POST" }),

  // Rules
  listRules: (projectId?: string) =>
    apiFetch<{ items: RuleRecord[] }>(`/rules${projectId ? `?project_id=${projectId}` : ""}`),
  saveRule: (project_id: string | null, spec: RuleSpec) =>
    apiFetch<RuleRecord>("/rules", {
      method: "POST",
      body: JSON.stringify({ project_id, spec }),
    }),
  deleteRule: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/rules/${id}`, { method: "DELETE" }),

  // Skills & MCP
  listSkills: (projectId?: string) =>
    apiFetch<{ items: SkillRecord[] }>(`/skills${projectId ? `?project_id=${projectId}` : ""}`),
  saveSkill: (project_id: string | null, spec: SkillSpec) =>
    apiFetch<SkillRecord>("/skills", {
      method: "POST",
      body: JSON.stringify({ project_id, spec }),
    }),
  deleteSkill: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/skills/${id}`, { method: "DELETE" }),
  listMcps: (projectId?: string) =>
    apiFetch<{ items: McpServerRecord[] }>(
      `/mcp-servers${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  saveMcp: (project_id: string | null, spec: Record<string, unknown>) =>
    apiFetch<McpServerRecord>("/mcp-servers", {
      method: "POST",
      body: JSON.stringify({ project_id, spec }),
    }),
  importMcps: (project_id: string | null, mcp_servers: Record<string, unknown>) =>
    apiFetch<{ imported: McpServerRecord[] }>("/mcp-servers/import", {
      method: "POST",
      body: JSON.stringify({ project_id, mcp_servers }),
    }),
  deleteMcp: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/mcp-servers/${id}`, { method: "DELETE" }),
  probeMcp: (id: string) =>
    apiFetch<{ ok: boolean; tools_count: number; tools: unknown[] }>(`/mcp-servers/${id}/probe`, {
      method: "POST",
    }),

  // Git Repositories
  listRepositories: (projectId: string) =>
    apiFetch<{ items: RepositoryRecord[] }>(`/projects/${projectId}/repositories`),
  saveRepository: (
    projectId: string,
    payload: {
      id?: string | null;
      name?: string;
      repo_url: string;
      default_branch?: string;
      work_branch_prefix?: string;
      credential_id?: string | null;
      local_path?: string | null;
    },
  ) =>
    apiFetch<RepositoryRecord>(`/projects/${projectId}/repositories`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteRepository: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/repositories/${id}`, { method: "DELETE" }),
  verifyRepository: (id: string) =>
    apiFetch<{ ok: boolean; branch?: string; head_sha?: string; branches?: string[] }>(
      `/repositories/${id}/verify`,
      { method: "POST" },
    ),

  // Workflows + revisions + preflight
  listWorkflows: (projectId?: string) =>
    apiFetch<{ items: WorkflowRecord[] }>(
      `/workflows${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  getWorkflowDetail: (id: string) =>
    apiFetch<{ workflow: WorkflowRecord; revisions: WorkflowRevisionRecord[] }>(`/workflows/${id}`),
  saveWorkflow: (payload: {
    project_id?: string | null;
    source_toml?: string;
    ir?: WorkflowIr;
    publish: boolean;
    /** 并发编辑乐观锁基线：提供时若库内 updated_at 更新则返回 409。 */
    expected_updated_at?: string;
  }) =>
    apiFetch<WorkflowRecord>("/workflows", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  setWorkflowEndpoint: (id: string, endpointName: string | null) =>
    apiFetch<{ workflow: WorkflowRecord; run_url: string | null }>(
      `/workflows/${id}/endpoint`,
      { method: "PUT", body: JSON.stringify({ endpoint_name: endpointName }) },
    ),
  runWorkflowByEndpoint: (
    endpointName: string,
    payload: {
      inputs?: unknown;
      skip_preflight?: boolean;
      repository_id?: string;
      base_branch?: string;
      work_branch?: string;
      issue_id?: string;
    },
  ) =>
    apiFetch<RunRecord>(`/run/${encodeURIComponent(endpointName)}`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  publishWorkflow: (id: string) =>
    apiFetch<WorkflowRecord>(`/workflows/${id}/publish`, { method: "POST" }),
  restoreWorkflowRevision: (id: string, rev: number) =>
    apiFetch<WorkflowRecord>(`/workflows/${id}/revisions/${rev}/restore`, { method: "POST" }),
  deleteWorkflow: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/workflows/${id}`, { method: "DELETE" }),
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
  preflightInline: (payload: { project_id?: string | null; source_toml?: string; ir?: WorkflowIr }) =>
    apiFetch<PreflightReport>("/workflows/preflight", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  preflightWorkflow: (id: string) =>
    apiFetch<PreflightReport>(`/workflows/${id}/preflight`, { method: "POST" }),
  cloneWorkflow: (id: string, target_project_id: string, as_extends = true) =>
    apiFetch<WorkflowRecord>(`/workflows/${id}/clone`, {
      method: "POST",
      body: JSON.stringify({ target_project_id, as_extends }),
    }),
  triggerRun: (
    workflowId: string,
    payload:
      | Record<string, unknown>
      | {
          inputs?: Record<string, unknown>;
          repository_id?: string | null;
          base_branch?: string | null;
          work_branch?: string | null;
          skip_preflight?: boolean;
        } = {},
  ) => {
    const body =
      "inputs" in payload || "repository_id" in payload || "base_branch" in payload
        ? payload
        : { inputs: payload };
    return apiFetch<RunRecord>(`/workflows/${workflowId}/runs`, {
      method: "POST",
      body: JSON.stringify(body),
    });
  },

  // Issues
  listIssues: (projectId: string, status?: string) =>
    apiFetch<{ items: IssueRecord[] }>(
      `/projects/${projectId}/issues${status ? `?status=${encodeURIComponent(status)}` : ""}`,
    ),
  createIssue: (
    projectId: string,
    payload: {
      title: string;
      description?: string;
      priority?: string;
      workflow_id?: string | null;
      repository_id?: string | null;
      base_branch?: string | null;
    },
  ) =>
    apiFetch<IssueRecord>(`/projects/${projectId}/issues`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  getIssue: (id: string) =>
    apiFetch<{ issue: IssueRecord; comments: IssueCommentRecord[] }>(`/issues/${id}`),
  updateIssue: (
    id: string,
    payload: {
      title?: string;
      description?: string;
      status?: string;
      priority?: string;
      workflow_id?: string | null;
      repository_id?: string | null;
      base_branch?: string | null;
      delivery_url?: string | null;
      assignee_id?: string | null;
    },
  ) =>
    apiFetch<IssueRecord>(`/issues/${id}`, {
      method: "PUT",
      body: JSON.stringify(payload),
    }),
  deleteIssue: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/issues/${id}`, { method: "DELETE" }),
  addIssueComment: (id: string, body: string) =>
    apiFetch<IssueCommentRecord>(`/issues/${id}/comments`, {
      method: "POST",
      body: JSON.stringify({ body }),
    }),
  dispatchIssue: (
    id: string,
    payload: {
      workflow_id?: string | null;
      repository_id?: string | null;
      base_branch?: string | null;
      work_branch?: string | null;
    } = {},
  ) =>
    apiFetch<{ issue: IssueRecord; run: RunRecord }>(`/issues/${id}/dispatch`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),

  // Runs & granular control
  listRuns: (projectId?: string) =>
    apiFetch<{ items: RunRecord[] }>(`/runs${projectId ? `?project_id=${projectId}` : ""}`),
  getRunDetail: (runId: string) =>
    apiFetch<{
      run: RunRecord;
      node_runs: NodeRunRecord[];
      artifacts: ArtifactRecord[];
      approvals: ApprovalRecord[];
      sandbox?: SandboxRecord | null;
    }>(`/runs/${runId}`),
  controlRun: (runId: string, action: "pause" | "resume" | "cancel" | "rerun") =>
    apiFetch<unknown>(`/runs/${runId}/${action}`, { method: "POST" }),
  deleteRun: (runId: string) =>
    apiFetch<{ deleted: boolean }>(`/runs/${runId}`, { method: "DELETE" }),
  passRunNode: (runId: string, node_id: string, reason?: string) =>
    apiFetch<{ ok: boolean }>(`/runs/${runId}/pass`, {
      method: "POST",
      body: JSON.stringify({ node_id, reason }),
    }),
  retryRunNode: (runId: string, node_id: string, feedback?: string) =>
    apiFetch<{ ok: boolean }>(`/runs/${runId}/retry`, {
      method: "POST",
      body: JSON.stringify({ node_id, feedback }),
    }),
  rerunFromNode: (runId: string, from_node_id: string, feedback?: string) =>
    apiFetch<{ ok: boolean }>(`/runs/${runId}/rerun-from`, {
      method: "POST",
      body: JSON.stringify({ from_node_id, feedback }),
    }),
  approveRun: (runId: string, feedback?: string) =>
    apiFetch<unknown>(`/runs/${runId}/approve`, {
      method: "POST",
      body: JSON.stringify({ feedback }),
    }),
  rejectRun: (runId: string, feedback?: string, reject_to?: string) =>
    apiFetch<unknown>(`/runs/${runId}/reject`, {
      method: "POST",
      body: JSON.stringify({ feedback, reject_to }),
    }),
  listEvents: (runId: string, afterSeq = 0) =>
    apiFetch<{ items: RunEventRecord[] }>(`/runs/${runId}/events?format=json&after_seq=${afterSeq}`),
  eventStreamUrl: (runId: string) => `/api/v1/runs/${runId}/events`,
  runLogsUrl: (runId: string) => `/api/v1/runs/${runId}/logs.txt`,
  artifactDownloadUrl: (artifactId: string) => `/api/v1/artifacts/${artifactId}/download`,
  artifactPreviewUrl: (artifactId: string) => `/api/v1/artifacts/${artifactId}/preview`,

  // Workspace RPC (Run / Sandbox)
  runWsTree: (runId: string, path = "") =>
    apiFetch<{ entries: WorkspaceTreeEntry[] }>(
      `/runs/${runId}/workspace/tree${path ? `?path=${encodeURIComponent(path)}` : ""}`,
    ),
  runWsReadFile: (runId: string, path: string) =>
    apiFetch<WorkspaceFileContent>(`/runs/${runId}/workspace/file?path=${encodeURIComponent(path)}`),
  runWsWriteFile: (runId: string, path: string, content: string, expected_sha256?: string) =>
    apiFetch<{ ok: boolean; path: string; sha256: string }>(`/runs/${runId}/workspace/file`, {
      method: "PUT",
      body: JSON.stringify({ path, content, expected_sha256 }),
    }),
  runWsSearch: (runId: string, q: string) =>
    apiFetch<{ hits: WorkspaceSearchHit[] }>(
      `/runs/${runId}/workspace/search?q=${encodeURIComponent(q)}`,
    ),
  runWsDiff: (runId: string) => apiFetch<WorkspaceDiffSummary>(`/runs/${runId}/workspace/diff`),
  runWsGitLog: (runId: string) =>
    apiFetch<{ commits: WorkspaceGitLogCommit[] }>(`/runs/${runId}/workspace/log`),
  runWsExec: (runId: string, command: string, timeout_secs = 60) =>
    apiFetch<WorkspaceExecResult>(`/runs/${runId}/workspace/exec`, {
      method: "POST",
      body: JSON.stringify({ command, timeout_secs }),
    }),

  sbxWsTree: (sandboxId: string, path = "") =>
    apiFetch<{ entries: WorkspaceTreeEntry[] }>(
      `/sandboxes/${sandboxId}/workspace/tree${path ? `?path=${encodeURIComponent(path)}` : ""}`,
    ),
  sbxWsReadFile: (sandboxId: string, path: string) =>
    apiFetch<WorkspaceFileContent>(
      `/sandboxes/${sandboxId}/workspace/file?path=${encodeURIComponent(path)}`,
    ),
  sbxWsWriteFile: (sandboxId: string, path: string, content: string, expected_sha256?: string) =>
    apiFetch<{ ok: boolean; path: string; sha256: string }>(
      `/sandboxes/${sandboxId}/workspace/file`,
      { method: "PUT", body: JSON.stringify({ path, content, expected_sha256 }) },
    ),
  sbxWsDiff: (sandboxId: string) =>
    apiFetch<WorkspaceDiffSummary>(`/sandboxes/${sandboxId}/workspace/diff`),
  sbxWsSearch: (sandboxId: string, q: string) =>
    apiFetch<{ hits: WorkspaceSearchHit[] }>(
      `/sandboxes/${sandboxId}/workspace/search?q=${encodeURIComponent(q)}`,
    ),
  sbxWsGitLog: (sandboxId: string) =>
    apiFetch<{ commits: WorkspaceGitLogCommit[] }>(`/sandboxes/${sandboxId}/workspace/log`),
  sbxWsExec: (sandboxId: string, command: string, timeout_secs = 60) =>
    apiFetch<WorkspaceExecResult>(`/sandboxes/${sandboxId}/workspace/exec`, {
      method: "POST",
      body: JSON.stringify({ command, timeout_secs }),
    }),

  // Approvals & Ops & Analytics
  listApprovals: (onlyPending = true) =>
    apiFetch<{ items: ApprovalRecord[] }>(`/approvals?only_pending=${onlyPending}`),
  decideApproval: (
    id: string,
    payload: {
      decision: "approve" | "guide" | "reject" | "submit" | "continue" | "jump" | "ignore";
      feedback?: string;
      reject_to?: string;
      input_values?: Record<string, unknown>;
      lock_version: number;
    },
  ) =>
    apiFetch<ApprovalRecord>(`/approvals/${id}/decide`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  listWebhooks: (projectId: string) =>
    apiFetch<{ items: WebhookRecord[] }>(`/projects/${projectId}/webhooks`),
  createWebhook: (projectId: string, workflow_id: string, name: string) =>
    apiFetch<{ secret: string; webhook: WebhookRecord }>(`/projects/${projectId}/webhooks`, {
      method: "POST",
      body: JSON.stringify({ workflow_id, name }),
    }),
  deleteWebhook: (projectId: string, wid: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/webhooks/${wid}`, { method: "DELETE" }),
  listSchedules: (projectId: string) =>
    apiFetch<{ items: ScheduleRecord[] }>(`/projects/${projectId}/schedules`),
  createSchedule: (projectId: string, workflow_id: string, name: string, cron_expr: string) =>
    apiFetch<ScheduleRecord>(`/projects/${projectId}/schedules`, {
      method: "POST",
      body: JSON.stringify({ workflow_id, name, cron_expr }),
    }),
  deleteSchedule: (projectId: string, sid: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/schedules/${sid}`, { method: "DELETE" }),
  toggleSchedule: (projectId: string, sid: string, enabled: boolean) =>
    apiFetch<ScheduleRecord>(`/projects/${projectId}/schedules/${sid}/toggle`, {
      method: "POST",
      body: JSON.stringify({ enabled }),
    }),
  runScheduleNow: (projectId: string, sid: string) =>
    apiFetch<{ ok: boolean; queued: number }>(`/projects/${projectId}/schedules/${sid}/run`, {
      method: "POST",
    }),
  listAuditLogs: (projectId?: string) =>
    apiFetch<{
      items: Array<{
        id: string;
        action: string;
        resource_type: string;
        created_at: string;
        detail: unknown;
      }>;
    }>(`/audit-logs${projectId ? `?project_id=${projectId}` : ""}`),
  getAnalytics: (projectId?: string, days = 30) => {
    const params = new URLSearchParams({ days: String(days) });
    if (projectId) params.set("project_id", projectId);
    return apiFetch<AnalyticsOverview>(`/analytics?${params.toString()}`);
  },
  getWorkflowMetrics: (projectId?: string, days = 30) => {
    const params = new URLSearchParams({ days: String(days) });
    if (projectId) params.set("project_id", projectId);
    return apiFetch<{ items: WorkflowMetricRow[] }>(`/workflow-metrics?${params.toString()}`);
  },
  listSandboxes: (projectId?: string, includeDestroyed = true) => {
    const params = new URLSearchParams();
    if (projectId) params.set("project_id", projectId);
    if (includeDestroyed) params.set("include_destroyed", "true");
    const q = params.toString();
    return apiFetch<{ items: SandboxRecord[] }>(`/sandboxes${q ? `?${q}` : ""}`);
  },
  createSandbox: (payload: {
    project_id?: string | null;
    key: string;
    name: string;
    driver: string;
    image?: string | null;
    isolated_workspace?: boolean;
    allowed_domains?: string[];
    init_commands?: string[];
    cpu_limit?: string | null;
    memory_mb?: number | null;
  }) =>
    apiFetch<SandboxRecord>("/sandboxes", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  startSandbox: (id: string) =>
    apiFetch<SandboxRecord>(`/sandboxes/${id}/start`, { method: "POST" }),
  stopSandbox: (id: string) =>
    apiFetch<SandboxRecord>(`/sandboxes/${id}/stop`, { method: "POST" }),
  resetSandbox: (id: string) =>
    apiFetch<SandboxRecord>(`/sandboxes/${id}/reset`, { method: "POST" }),
  deleteSandbox: (id: string) =>
    apiFetch<SandboxRecord>(`/sandboxes/${id}`, { method: "DELETE" }),
};
