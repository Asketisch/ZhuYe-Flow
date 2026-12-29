export interface UserInfo {
  id: string;
  email: string;
  display_name: string;
  platform_role: string;
}

export interface ProjectRecord {
  id: string;
  slug: string;
  name: string;
  description: string;
  archived_at?: string | null;
  business_domain_id?: string | null;
  created_by: string;
  created_at: string;
}

export interface ProjectMember {
  project_id: string;
  user_id: string;
  email: string;
  display_name: string;
  role: string;
  joined_at: string;
}

export interface CredentialSummary {
  id: string;
  scope: "user_personal" | "project_shared" | "platform_shared";
  owner_user_id?: string | null;
  project_id?: string | null;
  name: string;
  kind: string;
  masked_preview: string;
  created_at: string;
}

export interface HarnessDescriptor {
  id: string;
  display_name: string;
  in_process: boolean;
  kind?: string;
  description?: string;
  default_effort?: string;
  effort_levels?: string[];
  models?: Array<{ id: string; label: string; reasoning_efforts?: string[]; is_default?: boolean }>;
  supports_streaming?: boolean;
  supports_mcp?: boolean;
  supports_hooks?: boolean;
  supports_effort?: boolean;
  supports_resume?: boolean;
  supports_readonly?: boolean;
  supports_tool_policy?: boolean;
  required_env_keys?: string[];
}

export interface AgentHookSpec {
  id: string;
  name: string;
  event: string;
  matcher?: string | null;
  language: string;
  script: string;
  timeout_secs?: number;
}

export interface AgentRoleSpec {
  key: string;
  name: string;
  description?: string;
  prompt?: string;
  rules?: string[];
  skills?: string[];
  mcp_servers?: string[];
  allowed_tools?: string[];
  denied_tools?: string[];
  readonly?: boolean;
  default_harness?: string;
  default_model?: string;
  default_effort?: string;
  hooks?: AgentHookSpec[];
  toolhub_tools?: string[];
  allow_dynamic_tool_request?: boolean;
}

export interface AgentRoleRow {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  default_harness?: string | null;
  default_model?: string | null;
  spec_json: AgentRoleSpec;
  is_builtin: boolean;
}

export interface RoleRevisionRecord {
  id: string;
  role_id: string;
  revision: number;
  spec_json: AgentRoleSpec;
  summary: string;
  created_by?: string | null;
  created_at: string;
}

export interface RuleSpec {
  key: string;
  name: string;
  description?: string;
  content: string;
  priority: number;
  shared?: boolean;
}

export interface RuleRecord {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  content: string;
  priority: number;
  shared: boolean;
  is_builtin: boolean;
  created_at: string;
  updated_at: string;
}

export interface SkillSpec {
  key: string;
  name: string;
  content: string;
  files?: Record<string, string>;
}

export interface SkillRecord {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  content: string;
  files_json?: Record<string, string>;
  is_builtin: boolean;
}

export type McpServerSpec =
  | {
      key: string;
      name: string;
      transport: "stdio";
      command: string;
      args?: string[];
      env?: Record<string, string>;
    }
  | {
      key: string;
      name: string;
      transport: "streamable_http";
      url: string;
      headers?: Record<string, string>;
    };

export interface McpServerRecord {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  transport: string;
  spec_json: Record<string, unknown>;
  is_builtin: boolean;
}

export interface RepositoryRecord {
  id: string;
  project_id: string;
  name: string;
  repo_url: string;
  default_branch: string;
  work_branch_prefix: string;
  credential_id?: string | null;
  local_path?: string | null;
  created_at: string;
  updated_at: string;
}

export type EdgeCondition =
  | { type: "always" }
  | { type: "on_success" }
  | { type: "on_failure" }
  | { type: "route_label"; values: string[] }
  | { type: "artifact_pointer"; artifact: string; pointer: string; equals: unknown }
  | { type: "default" };

export interface EdgeSpec {
  id?: string | null;
  source: string;
  target: string;
  condition: EdgeCondition;
}

export interface VerificationGate {
  name: string;
  commands: string[];
  required: boolean;
}

export interface AgentSelfLoopPolicy {
  enabled: boolean;
  max_iterations: number;
  on_exhausted: string;
}

export type InputFieldType =
  | "text"
  | "textarea"
  | "number"
  | "boolean"
  | "select"
  | "multi_select"
  | "json"
  | "secret";

export interface InputFieldSpec {
  name: string;
  label: string;
  field_type: InputFieldType;
  required?: boolean;
  default?: unknown;
  options?: string[];
  placeholder?: string | null;
  description?: string | null;
  promote_to_var?: boolean;
}

export interface NodeInputSpec {
  prompt: string;
  fields?: InputFieldSpec[];
  assignee_roles?: string[];
  assignee_users?: string[];
}

export interface NodeInteractionSpec {
  pause_before?: boolean;
  pause_after?: boolean;
  before_input?: NodeInputSpec | null;
  after_input?: NodeInputSpec | null;
}

export type PauseMode = "after_current" | "immediate";
export type WorkspaceJumpPolicy = "keep" | "rollback_git";

export interface RuntimeBreakpoints {
  before: string[];
  after: string[];
}

export interface PendingJumpSpec {
  from_node_id?: string | null;
  target_node_id: string;
  reason?: string;
  feedback?: string | null;
  inputs?: Record<string, unknown>;
  variables_patch?: Record<string, unknown>;
  workspace_policy?: WorkspaceJumpPolicy;
}

export interface JumpTargetCandidate {
  node_id: string;
  title: string;
  kind: string;
  status?: string | null;
  distance: number;
  is_self: boolean;
  reset_nodes: string[];
  stale_artifact_count: number;
  git_head_sha?: string | null;
}

export interface GateFindingSpec {
  severity?: string | null;
  title?: string;
  evidence?: string | null;
  /** 兼容历史事件格式 */
  code?: string;
  message?: string;
  file?: string | null;
  line?: number | null;
}

export interface GateResultPayload {
  decision?: "pass" | "rework" | "fail" | "human" | string;
  reason?: string;
  action_required?: string | null;
  summary?: string | null;
  findings?: GateFindingSpec[];
  route?: string[] | string | null;
  jump_to?: string | null;
  input_schema?: InputFieldSpec[];
  artifacts?: unknown[];
  usage?: Record<string, unknown> | null;
}

export interface NodeExecutionPolicy {
  timeout_secs?: number | null;
  max_retries?: number;
  max_reworks?: number;
  max_runs?: number | null;
  reject_to?: string | null;
  allowed_jump_targets?: string[];
}

export interface ArtifactContract {
  name: string;
  path: string;
  media_type?: string | null;
  required: boolean;
}

export type SubFlowExecutionMode = "suspend_and_resume" | "inline";
export type SubFlowFailurePolicy = "fail" | "fallback_approval" | "continue_with_error";
export type SubFlowSandboxPolicy = "isolate" | "share_parent" | "seed_from_parent";

export interface SubflowInvocationPolicy {
  enabled: boolean;
  allowed_subflows?: string[];
  max_invocations_per_run?: number;
  default_wait_and_resume?: boolean;
  max_depth?: number;
}

export type AssetMergeMode = "inherit" | "extend" | "replace";

export interface AgentRuntimeProfileSpec {
  key: string;
  name: string;
  description?: string;
  harness?: string | null;
  model?: string | null;
  effort?: string | null;
  readonly?: boolean | null;
  skills?: string[];
  skills_mode?: AssetMergeMode;
  mcp_servers?: string[];
  mcp_mode?: AssetMergeMode;
  rules?: string[];
  rules_mode?: AssetMergeMode;
  allowed_tools?: string[];
  denied_tools?: string[];
  tool_policy_mode?: AssetMergeMode;
  enabled_plugins?: string[];
  disabled_plugins?: string[];
  toolhub_tools?: string[];
  sandbox?: SandboxOverridePatch | null;
  env?: Record<string, string>;
}

export interface AgentRuntimeProfileRow {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  spec_json: AgentRuntimeProfileSpec;
  is_builtin: boolean;
  created_at: string;
  updated_at: string;
}

export interface NodeSpec {
  id: string;
  title: string;
  kind: "task" | "agent" | "approval" | "sub_flow" | "discussion" | "join";
  executor?: string;
  role_ref?: string | null;
  topic?: string;
  max_rounds?: number;
  consensus_window?: number;
  judge?: boolean;
  participants?: Array<{
    role: string;
    role_ref?: string | null;
    system_prompt?: string | null;
    model?: string | null;
    max_turns?: number | null;
    allowed_tools?: string[];
    allowed_skills?: string[];
  }>;
  lead?: {
    role_ref?: string | null;
    system_prompt?: string | null;
    model?: string | null;
  } | null;
  output_artifact?: string | null;
  verdict_artifact?: string | null;
  harness?: string | null;
  model?: string | null;
  effort?: string | null;
  node_prompt?: string | null;
  verification?: VerificationGate[];
  self_loop?: AgentSelfLoopPolicy | null;
  toolhub_tools?: string[];
  capability_policy?: import("./flowExt").CapabilityExtensionPolicy | null;
  subflow_policy?: SubflowInvocationPolicy | null;
  runtime_profile_ref?: string | null;
  skills?: string[];
  skills_mode?: AssetMergeMode;
  mcp_servers?: string[];
  mcp_mode?: AssetMergeMode;
  rules?: string[];
  rules_mode?: AssetMergeMode;
  allowed_tools?: string[];
  denied_tools?: string[];
  tool_policy_mode?: AssetMergeMode;
  enabled_plugins?: string[];
  disabled_plugins?: string[];
  readonly?: boolean | null;
  prompt?: string;
  assignee_roles?: string[];
  assignee_users?: string[];
  reject_to?: string | null;
  workflow_ref?: string;
  version_pin?: number | null;
  input_mapping?: Record<string, string>;
  mode?: SubFlowExecutionMode | "concurrent" | "sequential";
  output_mapping?: Record<string, string>;
  on_failure?: SubFlowFailurePolicy;
  sandbox_policy?: SubFlowSandboxPolicy;
  timeout_secs?: number | null;
  enabled?: boolean;
  config?: Record<string, unknown>;
  inject_variables?: Record<string, unknown>;
  skip_condition?: string | null;
  artifact_outputs?: ArtifactContract[];
  join_rule?: "all_success" | "none_failed_min_one_success" | "any_success";
  policy?: NodeExecutionPolicy;
  ui?: { x: number; y: number } | null;
  interaction?: NodeInteractionSpec | null;
  sandbox?: SandboxOverridePatch | null;
}

export type SandboxNetworkMode = "none" | "allowlist" | "bridge" | "host";
export type SandboxPullPolicy = "if_not_present" | "always" | "never";
export type SandboxDriftPolicy = "warn" | "recreate" | "strict_fail";

export interface SandboxMountSpec {
  source: string;
  target: string;
  read_only?: boolean;
  kind?: "volume" | "cache" | "bind" | "tmpfs" | string;
}

export interface SandboxPortSpec {
  host_port: number;
  container_port: number;
  protocol?: string;
}

export interface SandboxEnvSpec {
  plain?: Record<string, string>;
  secret_refs?: Record<string, string>;
}

export interface SandboxSecuritySpec {
  user?: string | null;
  read_only_rootfs?: boolean;
  cap_add?: string[];
  cap_drop?: string[];
  no_new_privileges?: boolean;
  seccomp_profile?: string | null;
}

export interface SandboxOverridePatch {
  profile_ref?: string | null;
  driver?: string | null;
  sandbox_ref?: string | null;
  image?: string | null;
  working_dir?: string | null;
  network_mode?: SandboxNetworkMode | null;
  allowed_domains?: string[] | null;
  isolated_workspace?: boolean | null;
  init_commands?: string[] | null;
  cpu_limit?: string | null;
  memory_mb?: number | null;
  pids_limit?: number | null;
  disk_limit_mb?: number | null;
  shm_size_mb?: number | null;
  exec_timeout_secs?: number | null;
  idle_ttl_secs?: number | null;
  pull_policy?: SandboxPullPolicy | null;
  drift_policy?: SandboxDriftPolicy | null;
  llm_relay_mode?: "worker_relay" | "proxy_direct" | string | null;
  env?: SandboxEnvSpec;
  mounts?: SandboxMountSpec[];
  security?: SandboxSecuritySpec | null;
  labels?: Record<string, string>;
}

export interface SandboxSpec {
  mode?: "ephemeral" | "persistent";
  driver: string;
  sandbox_ref?: string | null;
  profile_ref?: string | null;
  image?: string | null;
  working_dir?: string | null;
  allowed_domains?: string[];
  isolated_workspace?: boolean;
  init_commands?: string[];
  cpu_limit?: string | null;
  memory_mb?: number | null;
  pids_limit?: number | null;
  disk_limit_mb?: number | null;
  shm_size_mb?: number | null;
  gpu_count?: number | null;
  exec_timeout_secs?: number | null;
  idle_ttl_secs?: number | null;
  network_mode?: SandboxNetworkMode | null;
  pull_policy?: SandboxPullPolicy;
  drift_policy?: SandboxDriftPolicy;
  llm_relay_mode?: "worker_relay" | "proxy_direct" | string;
  env?: SandboxEnvSpec;
  mounts?: SandboxMountSpec[];
  ports?: SandboxPortSpec[];
  dns?: string[];
  extra_hosts?: string[];
  security?: SandboxSecuritySpec;
  entrypoint?: string[];
  labels?: Record<string, string>;
}

export interface SandboxRecord {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  mode: "persistent" | "ephemeral";
  driver: string;
  status: string;
  image?: string | null;
  workspace_path?: string | null;
  container_name?: string | null;
  container_id?: string | null;
  source_sandbox_id?: string | null;
  bound_run_id?: string | null;
  active_run_id?: string | null;
  worker_id?: string | null;
  tier?: "hot" | "frozen" | "snapshot" | "detached" | string;
  snapshot_kind?: "gvisor_mem_checkpoint" | "docker_warm_commit" | string | null;
  snapshot_size_bytes?: number | null;
  last_wake_latency_ms?: number | null;
  spec_json: SandboxSpec;
  last_error?: string | null;
  last_used_at?: string | null;
  destroyed_at?: string | null;
  created_at: string;
  updated_at: string;
}

export interface WorkflowMetadata {
  metric_category?: string | null;
  sop_lane?: string | null;
  tags?: string[];
  repository_ref?: string | null;
  default_base_branch?: string | null;
  target_runner?: string | null;
  execution_pool?: string | null;
  preview?: {
    enabled?: boolean;
    node_id?: string;
    source_path?: string;
    index_file?: string;
    spa_fallback?: boolean;
  } | null;
}

export interface WorkflowRequirement {
  key: string;
  node_id?: string | null;
  label: string;
  hint?: string | null;
}

export interface WorkflowManagerSpec {
  enabled: boolean;
  role_ref?: string | null;
  harness?: string | null;
  model?: string | null;
  effort?: string | null;
  prompt?: string | null;
  readonly?: boolean;
  on_node_failure?: boolean;
  on_workflow_complete?: boolean;
  allow_completion_rework?: boolean;
  max_interventions?: number;
  timeout_secs?: number | null;
  on_exhausted?: "fail" | "human" | string;
  on_manager_error?: "fail" | "human" | "ignore" | string;
  allowed_next_workflows?: string[];
  max_entry_log_chars?: number;
  max_inline_cache_chars?: number;
}

export interface WorkflowIr {
  schema_version: string;
  key: string;
  name: string;
  description: string;
  extends?: string | null;
  metadata?: WorkflowMetadata;
  requirements?: WorkflowRequirement[];
  defaults: Record<string, unknown>;
  sandbox?: SandboxSpec;
  nodes: NodeSpec[];
  edges: EdgeSpec[];
  finally_nodes: NodeSpec[];
  manager?: WorkflowManagerSpec | null;
  capability_policy?: import("./flowExt").CapabilityExtensionPolicy | null;
  subflow_policy?: SubflowInvocationPolicy | null;
}

export interface WorkflowRecord {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  is_blueprint: boolean;
  extends_ref?: string | null;
  status: string;
  current_revision: number;
  published_revision?: number | null;
  source_toml: string;
  resolved_ir: WorkflowIr;
  updated_at: string;
  /** 命名运行端点（Deploy as API）：绑定后可经 /api/v1/run/{endpoint_name} 触发。 */
  endpoint_name?: string | null;
}

export interface WorkflowRevisionRecord {
  id: string;
  workflow_id: string;
  revision: number;
  source_toml: string;
  summary: string;
  created_by?: string | null;
  created_at: string;
}

export interface PreflightReport {
  ready: boolean;
  issues: Array<{
    severity: string;
    key: string;
    node_id?: string;
    code?: string;
    field_path?: string;
    message: string;
  }>;
}

export interface TokenUsage {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_usd: number;
  /** 产生该用量的执行器（Harness）标识；历史数据为空串。 */
  provider?: string;
  /** 产生该用量的模型标识，与 provider 共同定位费率卡条目。 */
  model?: string;
}

export interface RunRecord {
  id: string;
  project_id?: string | null;
  workflow_id: string;
  workflow_revision: number;
  status: string;
  workflow_snapshot: { workflow: WorkflowIr };
  inputs: Record<string, unknown>;
  variables: Record<string, unknown>;
  usage_totals: TokenUsage;
  repository_id?: string | null;
  base_branch?: string | null;
  work_branch?: string | null;
  git_commit_sha?: string | null;
  issue_id?: string | null;
  target_runner_id?: string | null;
  execution_pool?: string;
  run_kind?: string;
  taken_over_by?: string | null;
  pause_mode?: PauseMode;
  runtime_breakpoints?: RuntimeBreakpoints;
  pending_jump?: PendingJumpSpec | null;
  error?: string | null;
  created_at: string;
  started_at?: string | null;
  finished_at?: string | null;
}

export interface NodeRunRecord {
  id: string;
  run_id: string;
  node_id: string;
  attempt: number;
  rework_count: number;
  status: string;
  is_finally: boolean;
  phase?: string | null;
  outputs: Record<string, unknown>;
  gate_result?: GateResultPayload | null;
  route_decision?: string | Record<string, unknown> | null;
  usage?: TokenUsage | null;
  interaction_phase?: "before" | "during" | "after" | string | null;
  git_head_sha?: string | null;
  sandbox_id?: string | null;
  container_name?: string | null;
  duration_ms?: number | null;
  failure_reason?: string | null;
  current_activity?: string | null;
  session_id?: string | null;
  phase_timings?: import("./flowExt").NodePhaseTiming[];
  context_receipt?: import("./flowExt").NodeContextReceipt | null;
  rollout_uri?: string | null;
  error?: string | null;
  started_at?: string | null;
  finished_at?: string | null;
}

export interface ArtifactRecord {
  id: string;
  run_id: string;
  node_id: string;
  attempt: number;
  name: string;
  relative_path: string;
  media_type: string;
  size_bytes: number;
  is_stale: boolean;
  created_at: string;
}

export interface ApprovalRecord {
  id: string;
  run_id: string;
  project_id?: string | null;
  node_id: string;
  status: string;
  prompt: string;
  decision?: string | null;
  feedback?: string | null;
  reject_to?: string | null;
  interaction_kind?: "approval" | "breakpoint" | "input" | string;
  interaction_phase?: "before" | "during" | "after" | string;
  input_schema?: InputFieldSpec[];
  input_values?: Record<string, unknown>;
  node_attempt?: number | null;
  lock_version: number;
  created_at: string;
}

export interface RunEventRecord {
  seq: number;
  run_id: string;
  node_id?: string | null;
  category: string;
  event_type: string;
  attempt?: number | null;
  span_id?: string | null;
  parent_span_id?: string | null;
  stream?: string | null;
  truncated?: boolean;
  full_output_uri?: string | null;
  payload: unknown;
  created_at: string;
}

export interface IssueRecord {
  id: string;
  project_id: string;
  seq_num: number;
  title: string;
  description: string;
  status: string;
  priority: string;
  workflow_id?: string | null;
  repository_id?: string | null;
  base_branch?: string | null;
  latest_run_id?: string | null;
  delivery_url?: string | null;
  assignee_id?: string | null;
  created_at: string;
  updated_at: string;
}

export interface IssueCommentRecord {
  id: string;
  issue_id: string;
  author_user_id?: string | null;
  body: string;
  parent_comment_id?: string | null;
  entry_kind?: import("./flowRoadmap").CommentEntryKind | string;
  visibility?: "internal" | "external" | string;
  linked_run_id?: string | null;
  question_json?: import("./flowExt").StructuredQuestionSpec | null;
  question_answer_json?: import("./flowExt").StructuredQuestionAnswer | null;
  question_answered_at?: string | null;
  question_answered_by?: string | null;
  created_at: string;
}

export interface WorkspaceTreeEntry {
  path: string;
  name: string;
  kind: "file" | "dir";
  size_bytes: number;
}

export interface WorkspaceFileContent {
  path: string;
  sha256: string;
  size_bytes: number;
  is_text: boolean;
  content: string;
}

export interface WorkspaceSearchHit {
  path: string;
  line: number;
  snippet: string;
}

export interface WorkspaceGitChange {
  index_status: string;
  worktree_status: string;
  path: string;
}

export interface WorkspaceDiffSummary {
  is_git_repo: boolean;
  branch?: string | null;
  head_sha?: string | null;
  base_branch?: string | null;
  ahead_count: number;
  changes: WorkspaceGitChange[];
  unified_diff: string;
}

export interface WorkspaceGitLogCommit {
  sha: string;
  author: string;
  date: string;
  subject: string;
}

export interface WorkspaceExecResult {
  exit_code: number;
  stdout: string;
  stderr: string;
  duration_ms: number;
  timed_out?: boolean;
}

export interface BusinessDeliveryMetrics {
  p50_execution_ms: number;
  p95_execution_ms: number;
  merged_mrs: number;
  open_mrs: number;
  closed_issues: number;
  tokens_per_issue: number;
}

export interface BusinessDomainReportItem {
  domain_id?: string | null;
  domain_name: string;
  project_count: number;
  total_runs: number;
  succeeded_runs: number;
  failed_runs: number;
  merged_mrs: number;
  total_tokens: number;
  total_cost_usd: number;
  p50_cycle_ms: number;
  p95_cycle_ms: number;
}

export interface AnalyticsTrendPoint {
  day: string;
  total: number;
  succeeded: number;
  failed: number;
  tokens: number;
  cost_usd: number;
}

export interface AnalyticsOverview {
  total_runs: number;
  active_runs: number;
  waiting_approvals: number;
  succeeded_runs: number;
  failed_runs: number;
  cancelled_runs: number;
  success_rate: number;
  avg_duration_ms: number;
  total_reworks: number;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cache_read_tokens: number;
  total_cost_usd: number;
  delivery?: BusinessDeliveryMetrics;
  by_domain?: BusinessDomainReportItem[];
  trend?: AnalyticsTrendPoint[];
}

export interface WorkflowMetricRow {
  workflow_id: string;
  workflow_key: string;
  workflow_name: string;
  total_runs: number;
  succeeded_runs: number;
  failed_runs: number;
  cancelled_runs: number;
  active_runs: number;
  success_rate: number;
  avg_duration_ms: number;
  total_reworks: number;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cost_usd: number;
}

export interface ScheduleRecord {
  id: string;
  project_id: string;
  workflow_id: string;
  name: string;
  cron_expr: string;
  enabled: boolean;
  next_run_at?: string | null;
  last_run_at?: string | null;
}

export interface WebhookRecord {
  id: string;
  project_id: string;
  workflow_id: string;
  name: string;
  enabled: boolean;
}
