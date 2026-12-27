export type ActorAssigneeType = "user" | "agent_role" | "squad";
export type RunKind = "standard" | "single_node_debug" | "fork_replay";
export type CommentEntryKind = "human_comment" | "agent_summary" | "agent_trace" | "system_event";

export interface IssueHandoffRule {
  id: string;
  project_id: string;
  from_status: string;
  to_status: string;
  target_workflow_id?: string | null;
  handler_role_id?: string | null;
  auto_dispatch_confirm: boolean;
  next_status?: string | null;
  back_status?: string | null;
  enabled: boolean;
}

export interface IssueCycleItem {
  id: string;
  project_id: string;
  name: string;
  description: string;
  start_date: string;
  end_date: string;
  issue_count: number;
  created_at: string;
}

export interface IssueModuleItem {
  id: string;
  project_id: string;
  name: string;
  description: string;
  status: string;
  start_date?: string | null;
  target_date?: string | null;
  issue_count: number;
  created_at: string;
}

export interface IssueRelationItem {
  id: string;
  project_id: string;
  src_issue_id: string;
  dst_issue_id: string;
  relation_type: string;
  created_at: string;
}

export interface EntityBacklinkItem {
  id: string;
  project_id: string;
  src_type: string;
  src_id: string;
  src_sub_id: string;
  dst_type: string;
  dst_id: string;
  excerpt: string;
  created_at: string;
}

export interface EntityActivityItem {
  id: string;
  entity_type: string;
  entity_id: string;
  actor_type: string;
  verb: string;
  summary: string;
  created_at: string;
}

export interface WorkflowPinItem {
  workflow_id: string;
  user_id: string;
  node_id: string;
  payload_json: unknown;
  source_run_id?: string | null;
  is_trimmed: boolean;
  size_bytes: number;
  updated_at: string;
}

export interface RunCheckpointItem {
  id: string;
  run_id: string;
  parent_checkpoint_id?: string | null;
  step: number;
  source: string;
  node_id?: string | null;
  variables_hash: string;
  created_at: string;
}

export interface ClaimFunnelBucket {
  claim_outcome: "claimed" | "skipped" | "empty" | "deferred" | string;
  reason: string;
  count: number;
}

export interface BetaBinomialScore {
  alpha: number;
  beta: number;
  posterior_mean: number;
  sample_weight: number;
  half_life_days: number;
}

export interface ThreadedCommentItem {
  id: string;
  issue_id: string;
  author_user_id?: string | null;
  body: string;
  parent_comment_id?: string | null;
  entry_kind: CommentEntryKind | string;
  visibility: "internal" | "external" | string;
  linked_run_id?: string | null;
  question_json?: Record<string, unknown> | null;
  question_answer_json?: Record<string, unknown> | null;
  created_at: string;
}
