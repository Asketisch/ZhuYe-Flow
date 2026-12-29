import { apiFetch, apiFetchAllowStatus } from "./client";
import type {
  ApprovalRecord,
  JumpTargetCandidate,
  PauseMode,
  RunRecord,
  RuntimeBreakpoints,
  WorkspaceJumpPolicy,
} from "../types/flow";
import type { RunManagerOverview } from "../types/flowExt";
import type {
  ApiTokenItem,
  AssistantGenerationItem,
  AssistantMessageItem,
  AssistantRefItem,
  AssistantSessionItem,
  BusinessDomainItem,
  EvolutionFindingItem,
  EvolutionProposalItem,
  ExecutorCatalogItem,
  HostTrustItem,
  KnowledgeConnectorItem,
  KnowledgeSearchHitItem,
  KnowledgeUsageItem,
  McpMarketItem,
  MrDeliveryItem,
  NotificationBotItem,
  NotificationDeliveryItem,
  PlatformUserItem,
  ProjectJoinRequestItem,
  RoomMessageItem,
  RunEvaluationItem,
  RunPreviewItem,
  RunnerItem,
  RunnerTaskItem,
  ScheduleExecutionItem,
  ScheduleExtItem,
  SkillHubItem,
  TeamRoomItem,
  UserGitCredItem,
  DomainAssignmentItem,
  ModelPricingItem,
  CostReportItem,
} from "../types/flowExt";

export const flowExtApi = {
  // 模型费率卡与成本核算投影（上报金额优先，费率卡公价回退）
  listPricing: () => apiFetch<{ items: ModelPricingItem[] }>("/pricing"),
  createPricing: (payload: {
    provider: string;
    model: string;
    input_per_m_usd?: number;
    output_per_m_usd?: number;
    cache_read_per_m_usd?: number;
    cache_write_per_m_usd?: number;
    currency?: string;
    source?: string;
    note?: string;
    effective_from?: string;
  }) => apiFetch<ModelPricingItem>("/pricing", { method: "POST", body: JSON.stringify(payload) }),
  deletePricing: (id: string) => apiFetch<{ deleted: boolean }>(`/pricing/${id}`, { method: "DELETE" }),
  getCostReport: (projectId?: string, days?: number) => {
    const qs = new URLSearchParams();
    if (projectId) qs.set("project_id", projectId);
    if (days) qs.set("days", String(days));
    const suffix = qs.toString() ? `?${qs.toString()}` : "";
    return apiFetch<{
      days: number;
      project_id: string | null;
      report: CostReportItem;
      rate_card_size: number;
    }>(`/analytics/cost-report${suffix}`);
  },
  // 个人配置、API Token 揭示、Git SSH/HTTP、GitHub、平台账号及执行器目录
  listExecutorModels: (projectId?: string) =>
    apiFetch<{ items: ExecutorCatalogItem[] }>(
      `/executor-models${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`,
    ),
  listExecutorConfigs: (projectId?: string) =>
    apiFetch<{ items: import("../types/flowExt").ExecutorModelConfigItem[] }>(
      `/executor-configs${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`,
    ),
  upsertExecutorConfig: (payload: {
    scope: "user_personal" | "project_shared" | "platform_shared";
    project_id?: string | null;
    executor_id: string;
    api_protocol: string;
    base_url: string;
    api_key?: string;
    clear_api_key?: boolean;
    default_model: string;
    models: string[];
    enabled: boolean;
  }) =>
    apiFetch<import("../types/flowExt").ExecutorModelConfigItem>("/executor-configs", {
      method: "PUT",
      body: JSON.stringify(payload),
    }),
  deleteExecutorConfig: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/executor-configs/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  fetchExecutorModels: (payload: {
    config_id?: string | null;
    executor_id?: string;
    api_protocol?: string;
    base_url?: string;
    api_key?: string;
    persist?: boolean;
  }) =>
    apiFetch<import("../types/flowExt").FetchExecutorModelsResp>("/executor-configs/fetch-models", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  getMyPreferences: () => apiFetch<{ preferences: Record<string, unknown> }>("/users/me/preferences"),
  updateMyPreferences: (prefs: Record<string, unknown>) =>
    apiFetch<{ preferences: Record<string, unknown> }>("/users/me/preferences", {
      method: "PUT",
      body: JSON.stringify(prefs),
    }),
  listApiTokens: () => apiFetch<{ items: ApiTokenItem[] }>("/auth/api-tokens"),
  createApiToken: (name: string) =>
    apiFetch<{ token: string; record: ApiTokenItem }>("/auth/api-tokens", {
      method: "POST",
      body: JSON.stringify({ name, scopes: ["*"] }),
    }),
  revealApiToken: (id: string) => apiFetch<{ id: string; token: string }>(`/auth/api-tokens/${id}/reveal`),
  revokeApiToken: (id: string) =>
    apiFetch<{ revoked: boolean }>(`/auth/api-tokens/${id}`, { method: "DELETE" }),
  listMyGitCreds: () => apiFetch<{ items: UserGitCredItem[] }>("/users/me/git-credentials"),
  addMyGitCred: (payload: {
    kind: string;
    label: string;
    host?: string;
    username?: string;
    public_key?: string;
    secret: string;
  }) =>
    apiFetch<UserGitCredItem>("/users/me/git-credentials", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteMyGitCred: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/users/me/git-credentials/${id}`, { method: "DELETE" }),
  connectGithub: (token: string, username: string) =>
    apiFetch<Record<string, unknown>>("/auth/github", {
      method: "PUT",
      body: JSON.stringify({ token, username }),
    }),
  disconnectGithub: () => apiFetch<{ connected: boolean }>("/auth/github", { method: "DELETE" }),
  listHostTrust: () => apiFetch<{ items: HostTrustItem[] }>("/platform/hosts"),
  saveHostTrust: (payload: {
    kind: string;
    host: string;
    port?: number;
    fingerprint?: string;
    pinned_cert_pem?: string;
  }) =>
    apiFetch<HostTrustItem>("/platform/hosts", { method: "POST", body: JSON.stringify(payload) }),
  deleteHostTrust: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/platform/hosts/${id}`, { method: "DELETE" }),
  listPlatformUsers: () => apiFetch<{ items: PlatformUserItem[] }>("/users"),
  resetAccountPassword: (uid: string, password: string) =>
    apiFetch<{ reset: boolean }>(`/platform/accounts/${uid}/reset-password`, {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  disableAccount: (uid: string) =>
    apiFetch<{ user_id: string; is_active: boolean }>(`/platform/accounts/${uid}/disable`, {
      method: "POST",
    }),
  enableAccount: (uid: string) =>
    apiFetch<{ user_id: string; is_active: boolean }>(`/platform/accounts/${uid}/enable`, {
      method: "POST",
    }),

  // 业务域、项目归档与入组申请
  listBusinessDomains: () => apiFetch<{ items: BusinessDomainItem[] }>("/business-domains"),
  createBusinessDomain: (payload: { slug: string; name: string; description?: string }) =>
    apiFetch<BusinessDomainItem>("/business-domains", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteBusinessDomain: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/business-domains/${id}`, { method: "DELETE" }),
  assignProjectDomain: (projectId: string, business_domain_id: string | null, note = "") =>
    apiFetch<{ assigned: boolean }>(`/projects/${projectId}/business-domain`, {
      method: "POST",
      body: JSON.stringify({ business_domain_id, note }),
    }),
  listDomainAssignments: (projectId: string) =>
    apiFetch<{ items: DomainAssignmentItem[] }>(`/projects/${projectId}/business-domain-assignments`),
  getDomainReport: (days = 30) =>
    apiFetch<{ items: Array<Record<string, unknown>> }>(`/business-domain-report?days=${days}`),
  archiveProject: (projectId: string) =>
    apiFetch<{ archived: boolean }>(`/projects/${projectId}`, { method: "DELETE" }),
  restoreProject: (projectId: string) =>
    apiFetch<{ restored: boolean }>(`/projects/${projectId}/restore`, { method: "POST" }),
  listJoinRequests: (projectId: string) =>
    apiFetch<{ items: ProjectJoinRequestItem[] }>(`/projects/${projectId}/join-requests`),
  createJoinRequest: (projectId: string, requested_role: string, reason: string) =>
    apiFetch<ProjectJoinRequestItem>(`/projects/${projectId}/join-requests`, {
      method: "POST",
      body: JSON.stringify({ requested_role, reason }),
    }),
  withdrawJoinRequest: (id: string) =>
    apiFetch<ProjectJoinRequestItem>(`/project-join-requests/${id}/withdraw`, {
      method: "POST",
    }),
  decideJoinRequest: (id: string, approve: boolean, note = "") =>
    apiFetch<ProjectJoinRequestItem>(
      `/project-join-requests/${id}/${approve ? "approve" : "reject"}`,
      { method: "POST", body: JSON.stringify({ note }) },
    ),

  // 知识库、MCP 市场与 SkillHub
  listKnowledge: (projectId?: string) =>
    apiFetch<{ items: KnowledgeConnectorItem[] }>(
      `/knowledge/connectors${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createKnowledge: (payload: {
    scope: string;
    project_id?: string | null;
    provider: string;
    name: string;
    description?: string;
    base_url?: string;
    kb_id?: string;
    api_token?: string;
  }) =>
    apiFetch<KnowledgeConnectorItem>("/knowledge/connectors", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  checkKnowledge: (id: string) =>
    apiFetch<{ id: string; status: string }>(`/knowledge/connectors/${id}/check`, {
      method: "POST",
    }),
  toggleKnowledge: (id: string) =>
    apiFetch<{ id: string; enabled: boolean }>(`/knowledge/connectors/${id}/toggle`, {
      method: "POST",
    }),
  deleteKnowledge: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/knowledge/connectors/${id}`, { method: "DELETE" }),
  searchKnowledge: (query: string, projectId?: string, connectorId?: string) =>
    apiFetch<{ items: KnowledgeSearchHitItem[] }>("/knowledge/search", {
      method: "POST",
      body: JSON.stringify({
        query,
        project_id: projectId || null,
        connector_id: connectorId || null,
        limit: 20,
      }),
    }),
  listKnowledgeUsage: (projectId?: string) =>
    apiFetch<{ items: KnowledgeUsageItem[] }>(
      `/knowledge/usage${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  listMcpMarket: (q = "") =>
    apiFetch<{ items: McpMarketItem[] }>(`/mcp-market${q ? `?q=${encodeURIComponent(q)}` : ""}`),
  installMcpMarket: (slug: string, project_id?: string | null) =>
    apiFetch<Record<string, unknown>>(`/mcp-market/${encodeURIComponent(slug)}/install`, {
      method: "POST",
      body: JSON.stringify({ project_id: project_id || null }),
    }),
  listSkillHub: (q = "") =>
    apiFetch<{ items: SkillHubItem[] }>(
      `/skillhub/skills${q ? `?q=${encodeURIComponent(q)}` : ""}`,
    ),
  installSkillHub: (slug: string, project_id?: string | null) =>
    apiFetch<Record<string, unknown>>("/skillhub/install", {
      method: "POST",
      body: JSON.stringify({ slug, project_id: project_id || null }),
    }),

  // 通知机器人与团队协作室
  listBots: (projectId?: string) =>
    apiFetch<{ items: NotificationBotItem[] }>(
      `/notification-bots${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createBot: (payload: {
    project_id?: string | null;
    scope: string;
    channel: string;
    name: string;
    webhook_url: string;
    secret?: string;
    message_template?: string;
  }) =>
    apiFetch<NotificationBotItem>("/notification-bots", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  testBot: (id: string) =>
    apiFetch<NotificationDeliveryItem>(`/notification-bots/${id}/test`, { method: "POST" }),
  toggleBot: (id: string) =>
    apiFetch<NotificationBotItem>(`/notification-bots/${id}/toggle`, { method: "POST" }),
  deleteBot: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/notification-bots/${id}`, { method: "DELETE" }),
  listDeliveries: () => apiFetch<{ items: NotificationDeliveryItem[] }>("/notification-deliveries"),
  listRooms: (projectId: string) =>
    apiFetch<{ items: TeamRoomItem[] }>(`/projects/${projectId}/rooms`),
  createRoom: (projectId: string, title: string, description = "", topic = "") =>
    apiFetch<TeamRoomItem>(`/projects/${projectId}/rooms`, {
      method: "POST",
      body: JSON.stringify({ title, description, topic }),
    }),
  deleteRoom: (projectId: string, roomId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/rooms/${roomId}`, { method: "DELETE" }),
  listRoomMessages: (roomId: string) =>
    apiFetch<{ items: RoomMessageItem[] }>(`/rooms/${roomId}/messages`),
  postRoomMessage: (roomId: string, content: string) =>
    apiFetch<RoomMessageItem>(`/rooms/${roomId}/messages`, {
      method: "POST",
      body: JSON.stringify({ content }),
    }),

  // Run 预览、接管、评估、进化、MR、Issues 澄清/重开、Runners、AI 工作台
  getRunPreview: (runId: string) => apiFetch<RunPreviewItem>(`/runs/${runId}/preview`),
  stopRunPreview: (runId: string) =>
    apiFetch<{ stopped: boolean }>(`/runs/${runId}/preview/stop`, { method: "POST" }),
  takeoverRun: (runId: string) =>
    apiFetch<{ paused: boolean }>(`/runs/${runId}/takeover`, { method: "POST" }),
  releaseRun: (runId: string) =>
    apiFetch<{ released: boolean }>(`/runs/${runId}/release`, { method: "POST" }),
  getRunEval: (runId: string) => apiFetch<RunEvaluationItem>(`/runs/${runId}/eval`),
  evaluateRunNow: (runId: string) =>
    apiFetch<RunEvaluationItem>(`/runs/${runId}/eval`, { method: "POST" }),
  applyEvalRec: (runId: string, recId: string) =>
    apiFetch<RunEvaluationItem>(`/runs/${runId}/eval/recommendations/${recId}/apply`, {
      method: "POST",
    }),
  clarifyIssue: (issueId: string, question: string, apply_to_description = true) =>
    apiFetch<{ issue_id: string; clarification: string }>(`/issues/${issueId}/clarify`, {
      method: "POST",
      body: JSON.stringify({ question, apply_to_description }),
    }),
  reopenIssue: (issueId: string) =>
    apiFetch<Record<string, unknown>>(`/issues/${issueId}/reopen`, { method: "POST" }),
  closeIssue: (issueId: string) =>
    apiFetch<Record<string, unknown>>(`/issues/${issueId}/close`, { method: "POST" }),
  listMrs: (projectId: string) => apiFetch<{ items: MrDeliveryItem[] }>(`/projects/${projectId}/mrs`),
  createMr: (
    projectId: string,
    payload: {
      issue_id?: string;
      run_id?: string;
      mr_url: string;
      title: string;
      source_branch?: string;
      target_branch?: string;
    },
  ) =>
    apiFetch<MrDeliveryItem>(`/projects/${projectId}/mrs`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  syncMrStatus: (id: string, status: string) =>
    apiFetch<MrDeliveryItem>(`/mrs/${id}/sync`, {
      method: "POST",
      body: JSON.stringify({ status }),
    }),

  // RSI 进化与 Runners
  listEvolutionFindings: (projectId: string) =>
    apiFetch<{ items: EvolutionFindingItem[] }>(`/projects/${projectId}/evolution/findings`),
  createEvolutionFinding: (projectId: string, payload: { asset_kind: string; title: string; severity?: string }) =>
    apiFetch<EvolutionFindingItem>(`/projects/${projectId}/evolution/findings`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  listEvolutionProposals: (projectId: string) =>
    apiFetch<{ items: EvolutionProposalItem[] }>(`/projects/${projectId}/evolution/proposals`),
  createEvolutionProposal: (
    projectId: string,
    payload: {
      asset_kind: string;
      asset_name: string;
      rationale: string;
      patch_content: string;
      level?: number;
      diff?: Record<string, unknown>;
    },
  ) =>
    apiFetch<EvolutionProposalItem>(`/projects/${projectId}/evolution/proposals`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  replayProposal: (id: string) =>
    apiFetch<EvolutionProposalItem>(`/evolution/proposals/${id}/replay`, { method: "POST" }),
  canaryProposal: (id: string, canary_percent: number) =>
    apiFetch<EvolutionProposalItem>(`/evolution/proposals/${id}/canary`, {
      method: "POST",
      body: JSON.stringify({ canary_percent }),
    }),
  releaseProposal: (id: string) =>
    apiFetch<EvolutionProposalItem>(`/evolution/proposals/${id}/release`, { method: "POST" }),
  rollbackProposal: (id: string) =>
    apiFetch<EvolutionProposalItem>(`/evolution/proposals/${id}/rollback`, { method: "POST" }),

  listRunners: (projectId?: string) =>
    apiFetch<{ items: RunnerItem[] }>(`/runners${projectId ? `?project_id=${projectId}` : ""}`),
  createRunnerBindCode: (project_id?: string | null, label = "") =>
    apiFetch<{ bind_code: string }>("/runners/bind-codes", {
      method: "POST",
      body: JSON.stringify({ project_id: project_id || null, label, ttl_minutes: 30 }),
    }),
  updateRunner: (id: string, payload: { run_limit?: number; allow_privileged_sandbox?: boolean; status?: string }) =>
    apiFetch<RunnerItem>(`/runners/${id}`, { method: "PUT", body: JSON.stringify(payload) }),
  deleteRunner: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/runners/${id}`, { method: "DELETE" }),
  listRunnerTasks: (id: string) =>
    apiFetch<{ items: RunnerTaskItem[] }>(`/runners/${id}/tasks`),
  enqueueRunnerTask: (id: string, action: string, payload: Record<string, unknown> = {}) =>
    apiFetch<RunnerTaskItem>(`/runners/${id}/tasks`, {
      method: "POST",
      body: JSON.stringify({ action, payload }),
    }),

  // 扩展 AI 定时任务与共享市场
  listSchedulesExt: (projectId: string) =>
    apiFetch<{ items: ScheduleExtItem[] }>(`/projects/${projectId}/schedules-ext`),
  runScheduleExtNow: (projectId: string, sid: string) =>
    apiFetch<{ execution: ScheduleExecutionItem; run_id?: string | null }>(
      `/projects/${projectId}/schedules-ext/${sid}/run`,
      { method: "POST" },
    ),
  listScheduleExecutions: (scheduleId: string) =>
    apiFetch<{ items: ScheduleExecutionItem[] }>(`/schedules/${scheduleId}/executions`),
  listSharedSchedules: () =>
    apiFetch<{
      items: Array<{
        id: string;
        slug: string;
        name: string;
        description: string;
        category: string;
        cron_expr: string;
        task_mode: string;
        prompt_template: string;
        workflow_key: string;
        latest_version: number;
        install_count: number;
      }>;
      builtins: Array<{
        slug: string;
        name: string;
        description: string;
        cron_expr: string;
        task_mode: string;
        prompt_template: string;
      }>;
    }>("/shared-schedule-tasks"),
  publishSharedSchedule: (payload: {
    slug: string;
    name: string;
    description?: string;
    category?: string;
    cron_expr: string;
    task_mode: string;
    prompt_template: string;
    workflow_key?: string;
    changelog?: string;
  }) =>
    apiFetch<Record<string, unknown>>("/shared-schedule-tasks/publish", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  installSharedSchedule: (
    sharedId: string,
    payload: { project_id: string; name?: string; cron_expr?: string },
  ) =>
    apiFetch<ScheduleExtItem>(`/shared-schedule-tasks/${sharedId}/install`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  createExtSchedule: (
    projectId: string,
    payload: {
      name: string;
      cron_expr: string;
      task_mode: string;
      prompt_template: string;
      workflow_id?: string;
      assistant_executor?: string;
      assistant_model?: string;
      timeout_minutes?: number;
    },
  ) =>
    apiFetch<ScheduleExtItem>(`/projects/${projectId}/schedules-ext`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  previewCron: (cron_expr: string) =>
    apiFetch<{ next_occurrences: string[] }>("/schedules/cron-preview", {
      method: "POST",
      body: JSON.stringify({ cron_expr, count: 5 }),
    }),

  // AI 对话工作台
  listAssistantSessions: (projectId?: string) =>
    apiFetch<{ items: AssistantSessionItem[] }>(
      `/assistant/sessions${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createAssistantSession: (payload: {
    project_id?: string | null;
    title?: string;
    repository_id?: string | null;
    base_branch?: string | null;
    executor_id?: string;
    model?: string;
    reasoning_effort?: string;
    permission_mode?: string;
  }) =>
    apiFetch<AssistantSessionItem>("/assistant/sessions", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteAssistantSession: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/assistant/sessions/${id}`, { method: "DELETE" }),
  listAssistantMessages: (sessionId: string) =>
    apiFetch<{ items: AssistantMessageItem[]; generations: AssistantGenerationItem[] }>(
      `/assistant/sessions/${sessionId}/messages`,
    ),
  sendAssistantChat: (payload: {
    session_id?: string | null;
    project_id?: string | null;
    repository_id?: string | null;
    base_branch?: string | null;
    message: string;
    executor_id?: string;
    model?: string;
    reasoning_effort?: string;
    permission_mode?: string;
    refs?: AssistantRefItem[];
    extra?: Record<string, unknown>;
  }) =>
    apiFetch<{
      session_id: string;
      generation: AssistantGenerationItem;
      user_message: AssistantMessageItem;
      assistant_message: AssistantMessageItem;
      dispatched_run?: { id: string } | null;
    }>("/assistant/chat", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  confirmAssistantGen: (genId: string, decision: "approved" | "rejected") =>
    apiFetch<{ confirmed: boolean }>(`/assistant/generations/${genId}/confirm`, {
      method: "POST",
      body: JSON.stringify({ decision }),
    }),
  cancelAssistantGen: (genId: string) =>
    apiFetch<{ cancelled: boolean }>(`/assistant/generations/${genId}/cancel`, {
      method: "POST",
    }),
  steerAssistantGen: (genId: string, steer_text: string) =>
    apiFetch<{ steered: boolean }>(`/assistant/generations/${genId}/steer`, {
      method: "POST",
      body: JSON.stringify({ steer_text }),
    }),

  // DAG 交互控制：暂停策略、带补丁恢复、结构化输入、动态断点与前置节点跳转
  pauseRunWithMode: (runId: string, mode: PauseMode = "after_current") =>
    apiFetch<{ ok: boolean; action: string; mode: PauseMode }>(`/runs/${runId}/pause`, {
      method: "POST",
      body: JSON.stringify({ mode }),
    }),
  resumeRunWithPatch: (
    runId: string,
    payload: {
      variables_patch?: Record<string, unknown>;
      feedback?: string;
      node_id?: string;
    } = {},
  ) =>
    apiFetch<{ ok: boolean; action: string; run: RunRecord }>(`/runs/${runId}/resume`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  submitNodeInput: (
    runId: string,
    nodeId: string,
    payload: {
      action: "continue" | "submit" | "approve" | "guide" | "jump" | "reject" | "ignore";
      values?: Record<string, unknown>;
      feedback?: string;
      jump_to?: string;
      lock_version?: number;
    },
  ) =>
    apiFetch<{ ok: boolean; interaction: ApprovalRecord }>(
      `/runs/${runId}/nodes/${encodeURIComponent(nodeId)}/input`,
      {
        method: "POST",
        body: JSON.stringify(payload),
      },
    ),
  listJumpTargets: (runId: string, nodeId: string) =>
    apiFetch<{ items: JumpTargetCandidate[] }>(
      `/runs/${runId}/nodes/${encodeURIComponent(nodeId)}/jump-targets`,
    ),
  jumpToNode: (
    runId: string,
    payload: {
      from_node_id?: string | null;
      target_node_id: string;
      reason?: string;
      feedback?: string;
      inputs?: Record<string, unknown>;
      variables_patch?: Record<string, unknown>;
      workspace_policy?: WorkspaceJumpPolicy;
      pause_mode?: PauseMode;
    },
  ) =>
    apiFetch<{
      ok: boolean;
      deferred: boolean;
      reset_nodes?: string[];
      run: RunRecord;
    }>(`/runs/${runId}/jump`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  setRunBreakpoints: (runId: string, breakpoints: RuntimeBreakpoints) =>
    apiFetch<{ ok: boolean; runtime_breakpoints: RuntimeBreakpoints; run: RunRecord }>(
      `/runs/${runId}/breakpoints`,
      {
        method: "PUT",
        body: JSON.stringify(breakpoints),
      },
    ),

  // 工作流级管理 Agent 介入记录与双态节点汇报日志缓存
  getRunManager: (runId: string) =>
    apiFetch<RunManagerOverview>(`/runs/${runId}/manager`),
  downloadRunManagerReportCacheUrl: (runId: string) =>
    `/api/v1/runs/${runId}/manager/report-cache`,

  // 大节点进度总览、单节点多轮下钻与运行中引导
  getRunProgress: (runId: string) =>
    apiFetch<import("../types/flowExt").RunProgressOverview>(`/runs/${runId}/progress`),
  getNodeDetail: (runId: string, nodeId: string, attempt?: number, limit = 400) => {
    const qs = new URLSearchParams();
    if (attempt !== undefined) qs.set("attempt", String(attempt));
    if (limit) qs.set("limit", String(limit));
    return apiFetch<import("../types/flowExt").NodeDetailResponse>(
      `/runs/${runId}/nodes/${encodeURIComponent(nodeId)}/detail?${qs.toString()}`,
    );
  },
  steerRunNode: (runId: string, nodeId: string, content: string, node_attempt?: number) =>
    apiFetch<import("../types/flowExt").NodeSteerRecord>(
      `/runs/${runId}/nodes/${encodeURIComponent(nodeId)}/steer`,
      {
        method: "POST",
        body: JSON.stringify({ content, node_attempt }),
      },
    ),

  // Docker 沙箱模板、运行时探针、配置更新、扩展生命周期、控制台与 GC
  listSandboxProfiles: (projectId?: string) =>
    apiFetch<{ items: import("../types/flowExt").SandboxProfileItem[] }>(
      `/sandbox-profiles${projectId ? `?project_id=${projectId}` : ""}`,
    ),
  createSandboxProfile: (payload: {
    project_id?: string | null;
    key: string;
    name: string;
    description?: string;
    spec: import("../types/flow").SandboxSpec;
    is_default?: boolean;
  }) =>
    apiFetch<import("../types/flowExt").SandboxProfileItem>("/sandbox-profiles", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  updateSandboxProfile: (
    id: string,
    payload: {
      project_id?: string | null;
      key: string;
      name: string;
      description?: string;
      spec: import("../types/flow").SandboxSpec;
      is_default?: boolean;
    },
  ) =>
    apiFetch<import("../types/flowExt").SandboxProfileItem>(`/sandbox-profiles/${id}`, {
      method: "PUT",
      body: JSON.stringify(payload),
    }),
  deleteSandboxProfile: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/sandbox-profiles/${id}`, { method: "DELETE" }),
  getSandboxRuntimeInfo: () =>
    apiFetch<import("../types/flowExt").DockerRuntimeInfo>("/sandboxes/runtime-info"),
  gcSandboxes: (dry_run = true, failed_ttl_hours = 24) =>
    apiFetch<import("../types/flowExt").SandboxGcReport>("/sandboxes/gc", {
      method: "POST",
      body: JSON.stringify({ dry_run, failed_ttl_hours }),
    }),
  patchSandboxConfig: (
    id: string,
    payload: { name?: string; spec: import("../types/flow").SandboxSpec; profile_id?: string | null },
  ) =>
    apiFetch<{
      sandbox: import("../types/flow").SandboxRecord;
      spec_hash: string;
      drifted: boolean;
      meta?: import("../types/flowExt").SandboxRuntimeMeta | null;
    }>(`/sandboxes/${id}/config`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    }),
  pauseSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${id}/pause`, { method: "POST" }),
  unpauseSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${id}/unpause`, { method: "POST" }),
  restartSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${id}/restart`, { method: "POST" }),
  recreateSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${id}/recreate`, { method: "POST" }),
  cloneSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${id}/clone`, { method: "POST" }),
  getSandboxInspect: (id: string) =>
    apiFetch<{
      sandbox: import("../types/flow").SandboxRecord;
      meta?: import("../types/flowExt").SandboxRuntimeMeta | null;
      expected_spec_hash: string;
    }>(`/sandboxes/${id}/inspect`),
  getSandboxTop: (id: string) =>
    apiFetch<{ items: import("../types/flowExt").SandboxProcessEntry[] }>(`/sandboxes/${id}/top`),
  getSandboxLogs: (id: string, tail = 200, timestamps = true) =>
    apiFetch<{ items: import("../types/flowExt").SandboxLogChunk[] }>(
      `/sandboxes/${id}/logs?tail=${tail}&timestamps=${timestamps}`,
    ),
  listSandboxEvents: (id: string, limit = 100) =>
    apiFetch<{ items: import("../types/flowExt").SandboxEventItem[] }>(
      `/sandboxes/${id}/events?limit=${limit}`,
    ),
  sandboxConsoleSsePath: (id: string, kind: "logs" | "stats") => `/sandboxes/${id}/console/${kind}`,
  sandboxTerminalWsUrl: (id: string, shell = "/bin/sh", cols = 120, rows = 32) => {
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const qs = new URLSearchParams({ shell, cols: String(cols), rows: String(rows) });
    return `${proto}//${window.location.host}/api/v1/sandboxes/${id}/terminal/ws?${qs.toString()}`;
  },
  // 内置 ToolHub 与动态能力扩展造工具工单
  listToolHubTools: (params?: {
    project_id?: string | null;
    q?: string;
    runtime_kind?: string;
    status?: string;
    published_only?: boolean;
  }) => {
    const qs = new URLSearchParams();
    if (params?.project_id) qs.set("project_id", params.project_id);
    if (params?.q) qs.set("q", params.q);
    if (params?.runtime_kind) qs.set("runtime_kind", params.runtime_kind);
    if (params?.status) qs.set("status", params.status);
    if (params?.published_only) qs.set("published_only", "true");
    const suffix = qs.toString() ? `?${qs.toString()}` : "";
    return apiFetch<{ items: import("../types/flowExt").ToolHubToolItem[] }>(`/toolhub/tools${suffix}`);
  },
  getToolHubTool: (id: string) =>
    apiFetch<{
      tool: import("../types/flowExt").ToolHubToolItem;
      versions: import("../types/flowExt").ToolHubVersionItem[];
    }>(`/toolhub/tools/${id}`),
  createToolHubTool: (payload: {
    project_id?: string | null;
    spec: import("../types/flowExt").ToolHubSpec;
    changelog?: string;
    publish_now?: boolean;
  }) =>
    apiFetch<import("../types/flowExt").ToolHubToolItem>("/toolhub/tools", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  publishToolHubTool: (id: string, version?: string) =>
    apiFetch<import("../types/flowExt").ToolHubToolItem>(`/toolhub/tools/${id}/publish`, {
      method: "POST",
      body: JSON.stringify({ version }),
    }),
  deprecateToolHubTool: (id: string) =>
    apiFetch<import("../types/flowExt").ToolHubToolItem>(`/toolhub/tools/${id}/deprecate`, {
      method: "POST",
    }),
  rollbackToolHubTool: (id: string, version: string) =>
    apiFetch<import("../types/flowExt").ToolHubToolItem>(`/toolhub/tools/${id}/rollback`, {
      method: "POST",
      body: JSON.stringify({ version }),
    }),
  installToolHubTool: (id: string, project_id: string, key_override?: string) =>
    apiFetch<import("../types/flowExt").ToolHubToolItem>(`/toolhub/tools/${id}/install`, {
      method: "POST",
      body: JSON.stringify({ project_id, key_override }),
    }),
  getToolHubMetrics: (id: string) =>
    apiFetch<{
      tool_id: string;
      tool_key: string;
      total_invocations: number;
      succeeded_invocations: number;
      failed_invocations: number;
      success_rate: number;
      avg_duration_ms: number;
      last_invoked_at?: string | null;
      recent_failures: Array<{
        tool_version: string;
        run_id?: string | null;
        node_id?: string | null;
        duration_ms: number;
        error_summary?: string | null;
        invoked_at: string;
      }>;
    }>(`/toolhub/tools/${encodeURIComponent(id)}/metrics`),
  iterateToolHubTool: (
    id: string,
    payload: { title?: string; problem_statement?: string; failure_evidence?: string },
  ) =>
    apiFetch<{
      request: import("../types/flowExt").CapabilityRequestItem;
      forge_run: RunRecord;
    }>(`/toolhub/tools/${encodeURIComponent(id)}/iterate`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  validateToolHubSpec: (payload: {
    project_id?: string | null;
    spec?: import("../types/flowExt").ToolHubSpec;
    toml?: string;
  }) =>
    apiFetch<{
      valid: boolean;
      warnings: string[];
      errors: string[];
      spec: import("../types/flowExt").ToolHubSpec;
    }>("/toolhub/validate", {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  getProjectToolHubPolicy: (projectId: string) =>
    apiFetch<import("../types/flowExt").ToolHubGovernancePolicy>(`/projects/${projectId}/toolhub-policy`),
  updateProjectToolHubPolicy: (
    projectId: string,
    policy: import("../types/flowExt").ToolHubGovernancePolicy,
  ) =>
    apiFetch<import("../types/flowExt").ToolHubGovernancePolicy>(`/projects/${projectId}/toolhub-policy`, {
      method: "PUT",
      body: JSON.stringify(policy),
    }),
  listCapabilityRequests: (params?: {
    project_id?: string | null;
    origin_run_id?: string;
    status?: string;
  }) => {
    const qs = new URLSearchParams();
    if (params?.project_id) qs.set("project_id", params.project_id);
    if (params?.origin_run_id) qs.set("origin_run_id", params.origin_run_id);
    if (params?.status) qs.set("status", params.status);
    const suffix = qs.toString() ? `?${qs.toString()}` : "";
    return apiFetch<{ items: import("../types/flowExt").CapabilityRequestItem[] }>(
      `/capability-requests${suffix}`,
    );
  },
  createCapabilityRequest: (payload: {
    project_id?: string | null;
    origin_run_id?: string | null;
    origin_node_id?: string | null;
    mode?: import("../types/flowExt").CapabilityExtensionMode;
    title: string;
    problem_statement: string;
    desired_tool_key?: string | null;
    suggested_runtime?: import("../types/flowExt").ToolRuntimeKind;
    expected_output?: string;
  }) =>
    apiFetch<{
      request: import("../types/flowExt").CapabilityRequestItem;
      forge_run: RunRecord;
    }>("/capability-requests", {
      method: "POST",
      body: JSON.stringify(payload),
    }),

  // ── P0：审批内联证据包、分诊隔离队列与结构化澄清卡片 ────────────────────────
  getApprovalEvidence: (approvalId: string) =>
    apiFetch<import("../types/flowExt").ApprovalEvidenceSummary>(
      `/approvals/${approvalId}/evidence`,
    ),
  listTriage: (projectId: string, status?: string) =>
    apiFetch<{ items: import("../types/flowExt").TriageItemSummary[] }>(
      `/projects/${projectId}/triage${status ? `?status=${encodeURIComponent(status)}` : ""}`,
    ),
  createTriage: (
    projectId: string,
    payload: {
      title: string;
      description?: string;
      priority?: string;
      workflow_id?: string | null;
      repository_id?: string | null;
      base_branch?: string | null;
      source?: string;
      external_ref?: string;
    },
  ) =>
    apiFetch<import("../types/flowExt").TriageItemSummary>(`/projects/${projectId}/triage`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  decideTriage: (
    issueId: string,
    payload: {
      action: "accept" | "decline" | "snooze" | "duplicate" | "reopen";
      target_status?: "backlog" | "todo";
      duplicate_of_issue_id?: string | null;
      snoozed_until?: string | null;
      apply_workflow_id?: string | null;
      apply_priority?: string | null;
      dispatch_now?: boolean;
    },
  ) =>
    apiFetch<{
      item: import("../types/flowExt").TriageItemSummary;
      dispatched_run_id?: string | null;
    }>(`/triage/${issueId}/decide`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteTriage: (issueId: string) =>
    apiFetch<{ deleted: boolean }>(`/triage/${issueId}`, { method: "DELETE" }),
  addIssueQuestionComment: (
    issueId: string,
    payload: { body?: string; question: import("../types/flowExt").StructuredQuestionSpec },
  ) =>
    apiFetch<import("../types/flow").IssueCommentRecord>(`/issues/${issueId}/comments`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  answerIssueQuestion: (
    issueId: string,
    commentId: string,
    payload: import("../types/flowExt").StructuredQuestionAnswer,
  ) =>
    apiFetch<import("../types/flow").IssueCommentRecord>(
      `/issues/${issueId}/comments/${commentId}/answer`,
      { method: "POST", body: JSON.stringify(payload) },
    ),
  listRunSubflows: (runId: string) =>
    apiFetch<import("../types/flowExt").SubflowInvocationItem[]>(
      `/runs/${encodeURIComponent(runId)}/subflows`,
    ),
  listRuntimeProfiles: (projectId?: string) =>
    apiFetch<{ items: import("../types/flow").AgentRuntimeProfileRow[] }>(
      `/runtime-profiles${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`,
    ),
  saveRuntimeProfile: (
    projectId: string | null,
    spec: import("../types/flow").AgentRuntimeProfileSpec,
  ) =>
    apiFetch<import("../types/flow").AgentRuntimeProfileRow>("/runtime-profiles", {
      method: "POST",
      body: JSON.stringify({ project_id: projectId, spec }),
    }),
  updateRuntimeProfile: (
    id: string,
    spec: import("../types/flow").AgentRuntimeProfileSpec,
  ) =>
    apiFetch<import("../types/flow").AgentRuntimeProfileRow>(
      `/runtime-profiles/${encodeURIComponent(id)}`,
      { method: "PUT", body: JSON.stringify({ spec }) },
    ),
  deleteRuntimeProfile: (id: string) =>
    apiFetch<{ deleted: boolean }>(`/runtime-profiles/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  getSandboxTierStats: (projectId?: string) =>
    apiFetch<{
      counts: {
        hot_count: number;
        frozen_count: number;
        snapshot_count: number;
        detached_count: number;
        total_snapshot_bytes: number;
        avg_wake_latency_ms: number;
      };
      headroom: {
        total_ram_mb: number;
        available_ram_mb: number;
        used_ratio: number;
        psi_mem_some_avg10: number;
        psi_mem_full_avg10: number;
        zswap_available: boolean;
        runsc_available: boolean;
        hot_count: number;
        frozen_count: number;
        snapshot_count: number;
        detached_count: number;
      };
    }>(`/sandboxes/tier-stats${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`),
  freezeSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${encodeURIComponent(id)}/freeze`, {
      method: "POST",
    }),
  snapshotSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${encodeURIComponent(id)}/snapshot`, {
      method: "POST",
    }),
  wakeSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${encodeURIComponent(id)}/wake`, {
      method: "POST",
    }),
  detachSandbox: (id: string) =>
    apiFetch<import("../types/flow").SandboxRecord>(`/sandboxes/${encodeURIComponent(id)}/detach`, {
      method: "POST",
    }),

  // 定时任务守卫与熔断控制
  updateScheduleGuard: (
    projectId: string,
    scheduleId: string,
    payload: import("../types/flowExt").ScheduleGuardUpdateReq,
  ) =>
    apiFetch<ScheduleExtItem>(`/projects/${projectId}/schedules/${scheduleId}/guard`, {
      method: "PUT",
      body: JSON.stringify(payload),
    }),
  completeSchedule: (projectId: string, scheduleId: string) =>
    apiFetch<import("../types/flowExt").ScheduleCompleteResp>(
      `/projects/${projectId}/schedules/${scheduleId}/complete`,
      { method: "POST" },
    ),

  // MCP 网关审计事件
  listMcpEvents: (limit = 100) =>
    apiFetch<{ items: import("../types/flowExt").McpGatewayEventItem[] }>(
      `/mcp/events?limit=${encodeURIComponent(String(limit))}`,
    ),

  // 工作流包导出、只读暂存预检与确认导入
  exportWorkflowPackage: (workflowId: string) =>
    apiFetch<import("../types/flowExt").WorkflowPackage>(`/workflows/${workflowId}/export-package`),
  stageWorkflowPackage: (
    projectId: string,
    pkg: import("../types/flowExt").WorkflowPackage,
  ) =>
    apiFetch<import("../types/flowExt").WorkflowPackageStageReport>(
      `/projects/${projectId}/workflows/packages/stage`,
      { method: "POST", body: JSON.stringify(pkg) },
    ),
  importWorkflowPackage: (
    projectId: string,
    pkg: import("../types/flowExt").WorkflowPackage,
  ) =>
    apiFetch<import("../types/flowExt").WorkflowPackageImportResp>(
      `/projects/${projectId}/workflows/import-package`,
      { method: "POST", body: JSON.stringify(pkg) },
    ),

  // 对话工作台下一步输入建议
  getSuggestedPrompt: (sessionId: string) =>
    apiFetch<import("../types/flowExt").SuggestedPromptResp>(
      `/assistant/sessions/${sessionId}/suggested-prompt`,
    ),

  // 数据库 Schema 兼容性只读探针（允许 503 安全模式 JSON 响应）
  getSchemaCompat: () =>
    apiFetchAllowStatus<import("../types/flowExt").SchemaCompatResp>(
      "/system/schema-compat",
      [503],
    ),
};
