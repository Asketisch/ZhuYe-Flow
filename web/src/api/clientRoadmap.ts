import { apiFetch } from "./client";
import type {
  BetaBinomialScore,
  ClaimFunnelBucket,
  CommentEntryKind,
  EntityActivityItem,
  EntityBacklinkItem,
  IssueCycleItem,
  IssueHandoffRule,
  IssueModuleItem,
  IssueRelationItem,
  RunCheckpointItem,
  ThreadedCommentItem,
  WorkflowPinItem,
} from "../types/flowRoadmap";

/** P1–P2 演进路线图 API 客户端（统一复用基座 apiFetch）。 */
export const flowRoadmapApi = {
  // 多态责任人与看板交接规则
  assignActor: (
    issueId: string,
    payload: {
      assignee_type: "user" | "agent_role" | "squad";
      assignee_ref_id?: string | null;
      return_to_user_id?: string | null;
    },
  ) =>
    apiFetch<{ issue_id: string; assignee_type: string; effective_scopes: string[] }>(
      `/issues/${issueId}/assign-actor`,
      { method: "PUT", body: JSON.stringify(payload) },
    ),
  listHandoffRules: (projectId: string) =>
    apiFetch<{ items: IssueHandoffRule[] }>(`/projects/${projectId}/handoff-rules`),
  upsertHandoffRule: (projectId: string, payload: Partial<IssueHandoffRule> & { from_status: string; to_status: string }) =>
    apiFetch<IssueHandoffRule>(`/projects/${projectId}/handoff-rules`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteHandoffRule: (projectId: string, ruleId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/handoff-rules/${ruleId}`, {
      method: "DELETE",
    }),

  // Cycles / Modules / Relations / Views
  listCycles: (projectId: string) =>
    apiFetch<{ items: IssueCycleItem[] }>(`/projects/${projectId}/cycles`),
  createCycle: (projectId: string, payload: { name: string; description?: string; start_date: string; end_date: string }) =>
    apiFetch<IssueCycleItem>(`/projects/${projectId}/cycles`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteCycle: (projectId: string, cycleId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/cycles/${cycleId}`, {
      method: "DELETE",
    }),
  addIssueToCycle: (projectId: string, cycleId: string, issueId: string) =>
    apiFetch<{ ok: boolean }>(`/projects/${projectId}/cycles/${cycleId}/issues`, {
      method: "POST",
      body: JSON.stringify({ issue_id: issueId }),
    }),
  removeIssueFromCycle: (projectId: string, cycleId: string, issueId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/cycles/${cycleId}/issues/${issueId}`, {
      method: "DELETE",
    }),
  listModules: (projectId: string) =>
    apiFetch<{ items: IssueModuleItem[] }>(`/projects/${projectId}/modules`),
  createModule: (projectId: string, payload: { name: string; description?: string; status?: string; start_date?: string; target_date?: string }) =>
    apiFetch<IssueModuleItem>(`/projects/${projectId}/modules`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteModule: (projectId: string, moduleId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/modules/${moduleId}`, {
      method: "DELETE",
    }),
  addIssueToModule: (projectId: string, moduleId: string, issueId: string) =>
    apiFetch<{ ok: boolean }>(`/projects/${projectId}/modules/${moduleId}/issues`, {
      method: "POST",
      body: JSON.stringify({ issue_id: issueId }),
    }),
  removeIssueFromModule: (projectId: string, moduleId: string, issueId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/modules/${moduleId}/issues/${issueId}`, {
      method: "DELETE",
    }),
  listRelations: (projectId: string) =>
    apiFetch<{ items: IssueRelationItem[] }>(`/projects/${projectId}/issue-relations`),
  createRelation: (projectId: string, payload: { src_issue_id: string; dst_issue_id: string; relation_type: string }) =>
    apiFetch<IssueRelationItem>(`/projects/${projectId}/issue-relations`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  deleteRelation: (projectId: string, relationId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/issue-relations/${relationId}`, {
      method: "DELETE",
    }),
  deleteView: (projectId: string, viewId: string) =>
    apiFetch<{ deleted: boolean }>(`/projects/${projectId}/issue-views/${viewId}`, {
      method: "DELETE",
    }),

  // 线程化评论分层、活动流与反向引用
  listThreadedComments: (
    issueId: string,
    mode: "discussion" | "summary" | "all" = "summary",
    visibility?: "internal" | "external",
  ) =>
    apiFetch<{ items: ThreadedCommentItem[]; mode: string }>(
      `/issues/${issueId}/threaded-comments?mode=${encodeURIComponent(mode)}${visibility ? `&visibility=${encodeURIComponent(visibility)}` : ""}`,
    ),
  addThreadedComment: (
    issueId: string,
    payload: {
      body: string;
      parent_comment_id?: string | null;
      entry_kind?: CommentEntryKind;
      visibility?: "internal" | "external";
      linked_run_id?: string | null;
    },
  ) =>
    apiFetch<{ id: string; refs_indexed: number }>(`/issues/${issueId}/threaded-comments`, {
      method: "POST",
      body: JSON.stringify(payload),
    }),
  listActivities: (projectId: string, entityType: string, entityId: string) =>
    apiFetch<{ items: EntityActivityItem[] }>(
      `/projects/${projectId}/activities?entity_type=${encodeURIComponent(entityType)}&entity_id=${encodeURIComponent(entityId)}`,
    ),
  listBacklinks: (projectId: string, dstType: string, dstId: string) =>
    apiFetch<{ items: EntityBacklinkItem[] }>(
      `/projects/${projectId}/backlinks?dst_type=${encodeURIComponent(dstType)}&dst_id=${encodeURIComponent(dstId)}`,
    ),

  // Pin Data、单节点试跑、检查点分叉与对比
  listPins: (workflowId: string) =>
    apiFetch<{ items: WorkflowPinItem[] }>(`/workflows/${workflowId}/pins`),
  upsertPin: (workflowId: string, nodeId: string, payload_json: unknown, source_run_id?: string | null) =>
    apiFetch<WorkflowPinItem>(`/workflows/${workflowId}/pins/${encodeURIComponent(nodeId)}`, {
      method: "PUT",
      body: JSON.stringify({ payload_json, source_run_id, is_trimmed: false }),
    }),
  deletePin: (workflowId: string, nodeId: string) =>
    apiFetch<{ deleted: boolean }>(`/workflows/${workflowId}/pins/${encodeURIComponent(nodeId)}`, {
      method: "DELETE",
    }),
  testRunNode: (workflowId: string, nodeId: string, inputs: Record<string, unknown> = {}) =>
    apiFetch<{ run: { id: string }; run_kind: string }>(
      `/workflows/${workflowId}/nodes/${encodeURIComponent(nodeId)}/test-run`,
      { method: "POST", body: JSON.stringify({ inputs }) },
    ),
  listCheckpoints: (runId: string) =>
    apiFetch<{ checkpoints: RunCheckpointItem[]; forks: Array<[string, string, string | null, string]> }>(
      `/runs/${runId}/checkpoints`,
    ),
  forkRun: (runId: string, at_node_id: string, reason = "非破坏式分叉对比", inputs_override: Record<string, unknown> = {}) =>
    apiFetch<{ run: { id: string }; fork_from_run_id: string }>(`/runs/${runId}/fork`, {
      method: "POST",
      body: JSON.stringify({ at_node_id, reason, inputs_override }),
    }),
  compareRuns: (runA: string, runB: string) =>
    apiFetch<{
      run_a: { id: string; status: string; usage: Record<string, number>; eval_score?: number | null };
      run_b: { id: string; status: string; usage: Record<string, number>; eval_score?: number | null };
    }>(`/runs/${runA}/compare/${runB}`),

  // 认领漏斗与 RSI 后验得分
  getClaimFunnel: (projectId?: string | null) =>
    apiFetch<{ items: ClaimFunnelBucket[] }>(
      `/ops/claim-funnel${projectId ? `?project_id=${encodeURIComponent(projectId)}` : ""}`,
    ),
  computePosteriorScore: (
    samples: Array<{ age_days: number; succeeded: boolean; reworked?: boolean }>,
    half_life_days = 7,
  ) =>
    apiFetch<BetaBinomialScore>("/evolution/posterior-score", {
      method: "POST",
      body: JSON.stringify({ samples, half_life_days }),
    }),
};
