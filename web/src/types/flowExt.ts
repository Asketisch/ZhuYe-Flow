export interface ExecutorModelOption {
  id: string;
  label: string;
  reasoning_efforts: string[];
  is_default: boolean;
}

export type ModelApiProtocol = "openai_compat" | "anthropic" | "google" | "ollama";

export interface ExecutorCatalogItem {
  id: string;
  kind: string;
  display_name: string;
  description: string;
  builtin: boolean;
  configured: boolean;
  credential_source: string;
  default_effort: string;
  effort_levels: string[];
  models: ExecutorModelOption[];
  supports_streaming?: boolean;
  supports_mcp?: boolean;
  supports_hooks?: boolean;
  supports_effort?: boolean;
  supports_resume?: boolean;
  supports_readonly?: boolean;
  supports_tool_policy?: boolean;
  required_env_keys?: string[];
  api_protocol?: ModelApiProtocol | string | null;
  base_url?: string | null;
  has_api_key?: boolean;
  api_key_preview?: string | null;
  default_model?: string | null;
  config_scope?: "user_personal" | "project_shared" | "platform_shared" | string | null;
  models_fetched_at?: string | null;
}

export interface ExecutorModelConfigItem {
  id: string;
  scope: "user_personal" | "project_shared" | "platform_shared";
  owner_user_id?: string | null;
  project_id?: string | null;
  executor_id: string;
  api_protocol: ModelApiProtocol;
  base_url: string;
  has_api_key: boolean;
  api_key_preview: string;
  default_model: string;
  models: string[];
  models_fetched_at?: string | null;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface FetchedModelOption {
  id: string;
  label?: string | null;
}

export interface FetchExecutorModelsResp {
  protocol: string;
  endpoint_url: string;
  models: FetchedModelOption[];
  count: number;
  persisted: boolean;
}

export interface AssistantRefItem {
  kind: string;
  id: string;
  label: string;
  summary?: string;
}

export interface AssistantSessionItem {
  id: string;
  project_id?: string | null;
  title: string;
  executor_id: string;
  model: string;
  reasoning_effort: string;
  permission_mode: "auto" | "confirm" | "plan" | string;
  workspace_run_id?: string | null;
  usage: {
    input_tokens: number;
    output_tokens: number;
    cost_usd: number;
  };
  updated_at: string;
}

export interface AssistantMessageItem {
  id: string;
  session_id: string;
  role: string;
  content: string;
  executor_id: string;
  model: string;
  refs_json: AssistantRefItem[];
  activity_json: Array<{ kind: string; title: string; detail: string; status: string }>;
  assets_json?: Array<Record<string, unknown>>;
  token_usage_json: { input_tokens?: number; output_tokens?: number; cost_usd?: number };
  status: string;
  created_at: string;
}

export interface AssistantGenerationItem {
  id: string;
  session_id: string;
  status: string;
  steer_text?: string | null;
  approval_payload?: { action?: string; message?: string } | null;
  approved_decision?: string | null;
}

export interface KnowledgeConnectorItem {
  id: string;
  scope: string;
  project_id?: string | null;
  provider: string;
  name: string;
  description: string;
  base_url: string;
  kb_id: string;
  enabled: boolean;
  last_check_status: string;
  last_checked_at?: string | null;
}

export interface KnowledgeSearchHitItem {
  connector_id: string;
  connector_name: string;
  provider: string;
  title: string;
  source_path: string;
  snippet: string;
  score: number;
}

export interface McpMarketItem {
  slug: string;
  name: string;
  category: string;
  transport: string;
  url?: string;
  command?: string;
  description: string;
  tags: string[];
  official: boolean;
}

export interface SkillHubItem {
  slug: string;
  name: string;
  version: string;
  downloads: number;
  score: number;
  description: string;
  tags: string[];
}

export interface NotificationBotItem {
  id: string;
  project_id?: string | null;
  scope: string;
  channel: string;
  name: string;
  event_types: string[];
  message_template: string;
  write_approval: string;
  enabled: boolean;
  created_at: string;
}

export interface NotificationDeliveryItem {
  id: string;
  bot_id: string;
  event_type: string;
  status: string;
  response_code?: number | null;
  response_body: string;
  created_at: string;
}

export interface TeamRoomItem {
  id: string;
  project_id: string;
  title: string;
  description: string;
  topic: string;
  updated_at: string;
}

export interface RoomMessageItem {
  id: string;
  room_id: string;
  sender_type: string;
  content: string;
  created_at: string;
}

export interface RunPreviewItem {
  id: string;
  run_id: string;
  node_id: string;
  source_path: string;
  index_file: string;
  spa_fallback: boolean;
  file_count: number;
  total_bytes: number;
  status: string;
  preview_url: string;
}

export interface RunEvalDimensionItem {
  key: string;
  label: string;
  score: number;
  weight: number;
  findings: string[];
}

export interface RunEvalRecommendationItem {
  id: string;
  target_kind: string;
  target_key: string;
  title: string;
  rationale: string;
  patch_preview: string;
  applied: boolean;
}

export interface RunEvaluationItem {
  id: string;
  run_id: string;
  overall_score: number;
  grade: string;
  dimensions_json: Record<string, RunEvalDimensionItem>;
  deterministic_facts_json: Record<string, unknown>;
  summary: string;
  recommendations_json: RunEvalRecommendationItem[];
  applied_recommendations_json: string[];
  evaluated_by: string;
  updated_at: string;
}

export interface EvolutionFindingItem {
  id: string;
  project_id: string;
  asset_kind: string;
  severity: string;
  category: string;
  title: string;
  status: string;
  created_at: string;
}

export interface EvolutionProposalItem {
  id: string;
  project_id: string;
  asset_kind: string;
  asset_name: string;
  level: number;
  status: string;
  rationale: string;
  patch_content: string;
  baseline_metrics_json: Record<string, unknown>;
  replay_metrics_json: Record<string, unknown>;
  canary_percent: number;
  created_at: string;
}

export interface RunnerItem {
  id: string;
  name: string;
  hostname: string;
  os_arch: string;
  status: string;
  run_limit: number;
  active_runs: number;
  allow_privileged_sandbox: boolean;
  runtimes_json: Array<{ executor_id: string; available: boolean }>;
  last_heartbeat_at: string;
}

export interface BusinessDomainItem {
  id: string;
  slug: string;
  name: string;
  description: string;
}

export interface ProjectJoinRequestItem {
  id: string;
  project_id: string;
  requester_user_id: string;
  requested_role: string;
  reason: string;
  status: string;
  created_at: string;
}

export interface MrDeliveryItem {
  id: string;
  project_id: string;
  issue_id?: string | null;
  run_id?: string | null;
  mr_url: string;
  source_branch: string;
  target_branch: string;
  title: string;
  status: string;
  created_at: string;
}

export interface ApiTokenItem {
  id: string;
  name: string;
  token_prefix: string;
  created_at: string;
  revoked_at?: string | null;
}

export interface UserGitCredItem {
  id: string;
  kind: string;
  label: string;
  host: string;
  username: string;
  public_key: string;
  created_at: string;
}

export interface HostTrustItem {
  id: string;
  kind: string;
  host: string;
  port: number;
  fingerprint: string;
  pinned_cert_pem?: string;
}

export interface ScheduleExtItem {
  id: string;
  project_id: string;
  workflow_id: string;
  name: string;
  cron_expr: string;
  enabled: boolean;
  task_mode: string;
  prompt_template: string;
  assistant_executor?: string | null;
  assistant_model?: string | null;
  timeout_minutes: number;
  last_run_at?: string | null;
  next_run_at?: string | null;
  check_script?: string | null;
  ends_at?: string | null;
  ended_at?: string | null;
  end_reason?: string | null;
  failure_streak?: number;
  last_failure_kind?: string | null;
  backoff_until?: string | null;
  paused_reason?: string | null;
}

export interface ScheduleGuardUpdateReq {
  check_script?: string | null;
  ends_at?: string | null;
  resume?: boolean;
  reset_backoff?: boolean;
}

export interface ScheduleCompleteResp {
  already_ended: boolean;
  schedule: ScheduleExtItem;
  cancelled_queued_runs: number;
}

export interface McpGatewayEventItem {
  id: string;
  actor_scope_key: string;
  tool_name: string;
  is_write: boolean;
  outcome: string;
  request_id?: string | null;
  detail: string;
  created_at: string;
}

export interface SuggestedPromptResp {
  enabled: boolean;
  suggestion: string | null;
}

export interface WorkflowPackageManifest {
  schema_version: number;
  format_version?: number;
  min_app_version?: string | null;
  workflow_key: string;
  name: string;
  created_at: string;
  sha256: string;
}

export interface WorkflowPackage {
  manifest: WorkflowPackageManifest;
  canonical_toml: string;
}

export interface PackageLinkRequirement {
  kind: string;
  key: string;
  node_id?: string | null;
  needs_link: boolean;
}

export interface WorkflowPackageStageReport {
  manifest: WorkflowPackageManifest;
  node_count: number;
  node_ids: string[];
  needs_link: PackageLinkRequirement[];
  has_shell_or_http: boolean;
  schedules_paused_by_default: boolean;
}

export interface WorkflowPackageImportResp {
  workflow: { id: string; key: string; name: string };
  sha256: string;
  schema_version: number;
  format_version?: number;
  schedules_paused_by_default?: boolean;
}

export interface SchemaCompatReport {
  unknown_future_versions: string[];
  pending_migrations: string[];
  applied_count: number;
  expected_latest_version: string;
  safe_mode_required: boolean;
}

export interface SchemaCompatResp {
  status: "ok" | "upgrade_required" | "unavailable" | string;
  safe_mode_required: boolean;
  report?: SchemaCompatReport;
  error?: string;
}

export interface ScheduleExecutionItem {
  id: string;
  schedule_id: string;
  run_id?: string | null;
  task_mode: string;
  status: string;
  summary: string;
  output_text: string;
  notification_status: string;
  started_at: string;
  finished_at?: string | null;
}

export interface RunnerTaskItem {
  id: string;
  runner_id: string;
  run_id?: string | null;
  action: string;
  kind?: string;
  status: string;
  payload: Record<string, unknown>;
  result: Record<string, unknown>;
  error?: string | null;
  created_at: string;
  updated_at?: string;
}

export interface KnowledgeUsageItem {
  id: string;
  connector_id: string;
  project_id?: string | null;
  tool_name: string;
  query: string;
  hit_count: number;
  latency_ms: number;
  status: string;
  created_at: string;
}

export interface PlatformUserItem {
  id: string;
  email: string;
  display_name: string;
  platform_role: string;
  is_active: boolean;
  created_at: string;
}

export interface DomainAssignmentItem {
  id: string;
  project_id: string;
  business_domain_id?: string | null;
  note: string;
  created_at: string;
}

// ── 模型费率卡与成本核算投影 ─────────────────────────────────────────────
export interface ModelPricingItem {
  id?: string;
  provider: string;
  model: string;
  input_per_m_usd: number;
  output_per_m_usd: number;
  cache_read_per_m_usd: number;
  cache_write_per_m_usd: number;
  currency: string;
  source: string;
  note: string;
  effective_from: string;
}

export interface CostLineItem {
  provider: string;
  model: string;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  reasoning_tokens: number;
  reported_cost_usd: number;
  entries: number;
  pricing_source: "reported" | "rate_card" | "unknown";
  input_cost_usd: number;
  output_cost_usd: number;
  cache_read_cost_usd: number;
  cache_write_cost_usd: number;
  total_cost_usd: number;
}

export interface CostReportItem {
  rows: CostLineItem[];
  total_cost_usd: number;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cache_read_tokens: number;
  total_cache_write_tokens: number;
  priced_coverage: number;
}

// ── 工作流级管理 Agent 与节点汇报日志缓存 ──────────────────────────────────
export interface NodeReportEntryItem {
  seq: number;
  node_id: string;
  title: string;
  kind: string;
  attempt: number;
  rework_count: number;
  status: "ok" | "failed";
  node_status: string;
  handled_by?: string | null;
  duration_ms: number;
  summary: string;
  outputs_digest: Record<string, unknown>;
  artifacts: string[];
  log_excerpt: string;
  error?: string | null;
  recorded_at: string;
}

export interface ManagerInterventionItem {
  id: string;
  run_id: string;
  seq: number;
  trigger_kind: "node_failed" | "workflow_completed" | string;
  trigger_node_id?: string | null;
  trigger_node_attempt?: number | null;
  status: "running" | "decided" | "error" | "budget_exhausted" | string;
  harness: string;
  model?: string | null;
  report_cache_uri?: string | null;
  cached_report_count: number;
  decision_action?: string | null;
  decision_json?: Record<string, unknown> | null;
  summary?: string | null;
  next_steps: string[];
  triggered_run_id?: string | null;
  usage: Record<string, unknown>;
  error?: string | null;
  started_at: string;
  finished_at?: string | null;
}

export interface RunManagerOverview {
  run_id: string;
  manager_spec?: import("./flow").WorkflowManagerSpec | null;
  has_cache_file: boolean;
  report_cache_uri?: string | null;
  summary: {
    total_reports: number;
    ok_reports: number;
    failed_reports: number;
    total_interventions: number;
    failure_interventions: number;
    final_summary?: string | null;
    next_steps: string[];
    triggered_run_id?: string | null;
  };
  interventions: ManagerInterventionItem[];
  reports: NodeReportEntryItem[];
}

// ── Docker 沙箱模板、控制台观测、大节点进度与运行中引导 ──────────────────────
export interface SandboxProfileItem {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  spec_json: import("./flow").SandboxSpec;
  is_default: boolean;
  is_builtin: boolean;
  created_at: string;
  updated_at: string;
}

export interface SandboxRuntimeSnapshot {
  container_id?: string | null;
  container_name?: string | null;
  state?: string | null;
  health_status?: string | null;
  oom_killed?: boolean;
  restart_count?: number;
  exit_code?: number | null;
  image_digest?: string | null;
  spec_hash?: string | null;
  drifted?: boolean;
  network_mode?: string | null;
  user?: string | null;
  read_only_rootfs?: boolean;
  mounts?: import("./flow").SandboxMountSpec[];
  env_keys?: string[];
  labels?: Record<string, string>;
  started_at?: string | null;
  probed_at?: string | null;
}

export interface SandboxStatsSample {
  cpu_percent: number;
  memory_used_bytes: number;
  memory_limit_bytes: number;
  net_rx_bytes: number;
  net_tx_bytes: number;
  block_read_bytes: number;
  block_write_bytes: number;
  pids: number;
  workspace_disk_bytes: number;
  sampled_at: string;
}

export interface SandboxProcessEntry {
  pid: string;
  user: string;
  cpu: string;
  mem: string;
  command: string;
}

export interface SandboxLogChunk {
  stream: string;
  line: string;
  timestamp?: string | null;
}

export interface SandboxEventItem {
  id: number;
  sandbox_id: string;
  run_id?: string | null;
  event_type: string;
  severity: string;
  message: string;
  payload: Record<string, unknown>;
  created_at: string;
}

export interface SandboxRuntimeMeta {
  sandbox_id: string;
  spec_hash?: string | null;
  health_status: string;
  runtime_snapshot?: SandboxRuntimeSnapshot | null;
  last_stats?: SandboxStatsSample | null;
  updated_at?: string;
}

export interface SandboxGcReport {
  dry_run: boolean;
  total_items: number;
  total_bytes_reclaimed?: number;
  skipped_active?: number;
  items: Array<{
    sandbox_id?: string | null;
    target: string;
    action: string;
    reason?: string;
    bytes?: number;
    status?: string;
    bound_run_id?: string | null;
  }>;
  errors?: string[];
}

export interface DockerRuntimeInfo {
  available: boolean;
  version?: string | null;
  storage_driver?: string | null;
  default_image: string;
  default_image_present: boolean;
  local_images: string[];
  managed_container_count: number;
  disk_free_bytes?: number | null;
  error?: string | null;
  checked_at?: string | null;
}

export interface NodePhaseTiming {
  phase: string;
  recorded_at: string;
  phase_elapsed_ms: number;
  total_elapsed_ms: number;
}

export interface NodeContextReceipt {
  harness?: string | null;
  model?: string | null;
  role_ref?: string | null;
  rule_keys?: string[];
  skill_keys?: string[];
  mcp_keys?: string[];
  sandbox_driver?: string | null;
  sandbox_image?: string | null;
  sandbox_image_digest?: string | null;
  network_mode?: string | null;
  injected_env_keys?: string[];
  injected_secret_names?: string[];
  repo_instructions_file?: string | null;
  repo_instructions_sha256?: string | null;
  spec_hash?: string | null;
  runtime_profile_ref?: string | null;
  allowed_tools?: string[];
  denied_tools?: string[];
  enabled_plugins?: string[];
  disabled_plugins?: string[];
  sandbox_slot_container?: string | null;
  [key: string]: unknown;
}

export interface GateSummary {
  total: number;
  passed: number;
  failed: number;
  decision?: string | null;
}

export interface ChildRunSummary {
  run_id: string;
  workflow_id: string;
  status: string;
  total_nodes: number;
  completed_nodes: number;
  usage: import("./flow").TokenUsage;
}

export interface MacroNodeProgress {
  node_id: string;
  title: string;
  kind: string;
  subtitle?: string | null;
  is_finally: boolean;
  enabled: boolean;
  status: string;
  attempt_count: number;
  latest_attempt: number;
  rework_count: number;
  duration_ms?: number | null;
  phase_timings: NodePhaseTiming[];
  usage: import("./flow").TokenUsage;
  current_activity?: string | null;
  latest_error?: string | null;
  failure_reason?: string | null;
  gate_summary?: GateSummary | null;
  artifact_count: number;
  event_count: number;
  tool_call_count: number;
  steers_count: number;
  child_run?: ChildRunSummary | null;
  sandbox_id?: string | null;
  container_name?: string | null;
  started_at?: string | null;
  finished_at?: string | null;
}

export interface RunSandboxSummary {
  id: string;
  name: string;
  mode: string;
  driver: string;
  status: string;
  image?: string | null;
  container_name?: string | null;
  health_status?: string | null;
}

export interface RunProgressOverview {
  run_id: string;
  status: string;
  total_nodes: number;
  completed_nodes: number;
  running_nodes: number;
  waiting_nodes: number;
  failed_nodes: number;
  skipped_nodes: number;
  progress_pct: number;
  elapsed_ms?: number | null;
  usage_totals: import("./flow").TokenUsage;
  usage_by_model: Record<string, import("./flow").TokenUsage>;
  active_node_ids: string[];
  sandbox_summary?: RunSandboxSummary | null;
  nodes: MacroNodeProgress[];
  finally_nodes: MacroNodeProgress[];
}

export interface AgentTraceItem {
  seq: number;
  kind: string;
  event_type?: string;
  title: string;
  detail?: string | null;
  attempt?: number | null;
  span_id?: string | null;
  parent_span_id?: string | null;
  stream?: string | null;
  truncated: boolean;
  full_output_uri?: string | null;
  payload: Record<string, unknown>;
  created_at: string;
}

export interface NodeSteerRecord {
  id: string;
  run_id: string;
  node_id: string;
  node_attempt?: number | null;
  content: string;
  status: string;
  created_by?: string | null;
  delivered_at?: string | null;
  created_at: string;
}

export interface NodeDetailResponse {
  run_id: string;
  node_id: string;
  attempts: import("./flow").NodeRunRecord[];
  artifacts: import("./flow").ArtifactRecord[];
  context_receipt?: NodeContextReceipt | null;
  steers: NodeSteerRecord[];
  trace: AgentTraceItem[];
}

export type ToolRuntimeKind = "script" | "http_template" | "composite" | "mcp_adapter" | "wasm";
export type ToolHubStatus = "draft" | "verifying" | "published" | "deprecated";
export type ToolRiskLevel = "low" | "medium" | "high";
export type CapabilityExtensionMode = "wait_and_resume" | "async";

export interface CapabilityExtensionPolicy {
  enabled: boolean;
  default_mode: CapabilityExtensionMode;
  allow_auto_trigger?: boolean;
  max_requests_per_run?: number;
  forge_workflow_key?: string;
  auto_publish_on_green?: boolean | null;
  skip_plan_approval_for_low_risk?: boolean | null;
}

export interface ToolHubSpec {
  key: string;
  name: string;
  version: string;
  description: string;
  category?: string;
  tags?: string[];
  risk_level?: ToolRiskLevel;
  status?: ToolHubStatus;
  readonly?: boolean;
  input_schema?: Record<string, unknown>;
  output_schema?: Record<string, unknown>;
  required_secrets?: string[];
  allowed_domains?: string[];
  runtime: Record<string, unknown>;
  test_cases?: Array<Record<string, unknown>>;
  export_as_mcp?: boolean;
  shared?: boolean;
}

export interface ToolHubToolItem {
  id: string;
  project_id?: string | null;
  key: string;
  name: string;
  description: string;
  category: string;
  tags: string[];
  runtime_kind: ToolRuntimeKind | string;
  risk_level: ToolRiskLevel | string;
  status: ToolHubStatus | string;
  latest_version: string;
  published_version?: string | null;
  spec_json: ToolHubSpec;
  readonly: boolean;
  shared: boolean;
  is_builtin: boolean;
  usage_count: number;
  success_count: number;
  created_by?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ToolHubVersionItem {
  id: string;
  tool_id: string;
  version: string;
  spec_json: ToolHubSpec;
  artifact_uri?: string | null;
  artifact_sha256?: string | null;
  test_report: Record<string, unknown>;
  changelog: string;
  source_run_id?: string | null;
  published_by?: string | null;
  created_at: string;
}

export interface ToolHubGovernancePolicy {
  auto_publish_on_green: boolean;
  require_plan_approval: boolean;
  allow_wasm: boolean;
  allow_network_tools: boolean;
  default_forge_workflow_key: string;
}

export interface CapabilityRequestItem {
  id: string;
  project_id?: string | null;
  origin_run_id?: string | null;
  origin_node_id?: string | null;
  origin_attempt?: number | null;
  forge_run_id?: string | null;
  mode: CapabilityExtensionMode | string;
  status: string;
  title: string;
  desired_tool_key?: string | null;
  request_payload: Record<string, unknown>;
  resolved_tool_key?: string | null;
  resolved_tool_version?: string | null;
  resolution_note?: string | null;
  created_by?: string | null;
  created_at: string;
  updated_at: string;
}

// ── P0 协同增强：审批证据包、分诊隔离队列与结构化澄清卡片 ────────────────────
export interface ApprovalEvidenceArtifact {
  id: string;
  name: string;
  relative_path: string;
  media_type: string;
  size_bytes: number;
  is_html_preview: boolean;
  content_kind?: "html" | "image" | "video" | "text" | "other" | string | null;
  preview_url: string;
}

export interface ApprovalEvidenceSummary {
  approval_id: string;
  run_id: string;
  node_id: string;
  node_title: string;
  run_status: string;
  workflow_name: string;
  interaction_kind: string;
  interaction_phase: string;
  wait_reason: string;
  upstream_nodes?: string[];
  next_on_approve?: string[];
  next_on_reject?: string | null;
  turns_exhausted: boolean;
  proof_status?: "verified" | "missing" | "failed" | string | null;
  gate_summary?: string | null;
  gate_findings?: Array<{
    severity?: string;
    title: string;
    evidence?: string | null;
  }>;
  artifacts?: ApprovalEvidenceArtifact[];
  preview_url?: string | null;
  source_issue_seq?: number | null;
  clarification_comment_count?: number | null;
  has_workspace_diff: boolean;
  git_head_sha?: string | null;
  work_branch?: string | null;
}

export interface TriageDuplicateCandidate {
  issue_id: string;
  seq_num: number;
  title: string;
  status: string;
  score: number;
  reason: string;
}

export interface TriageSuggestion {
  suggested_priority?: string | null;
  priority_reason?: string | null;
  suggested_workflow_id?: string | null;
  suggested_workflow_name?: string | null;
  workflow_reason?: string | null;
  suggested_labels?: string[];
  duplicate_candidates?: TriageDuplicateCandidate[];
  confidence: number;
  rationale: string;
}

export interface TriageItemSummary {
  issue_id: string;
  project_id: string;
  seq_num: number;
  title: string;
  description: string;
  priority: string;
  issue_status: string;
  workflow_id?: string | null;
  repository_id?: string | null;
  base_branch?: string | null;
  triage_status: "pending" | "accepted" | "declined" | "snoozed" | "duplicate" | string;
  source: string;
  external_ref?: string | null;
  duplicate_of_issue_id?: string | null;
  snoozed_until?: string | null;
  suggestions: TriageSuggestion;
  decided_by?: string | null;
  decided_at?: string | null;
  created_at: string;
  updated_at: string;
}

export interface StructuredQuestionField {
  id: string;
  label: string;
  kind: "single_select" | "multi_select" | "text" | "boolean";
  required?: boolean;
  options?: string[];
  placeholder?: string | null;
  description?: string | null;
}

export interface StructuredQuestionSpec {
  title: string;
  summary?: string | null;
  allow_other?: boolean;
  questions: StructuredQuestionField[];
}

export interface StructuredQuestionAnswer {
  answers: Record<string, unknown>;
  note?: string | null;
}

export interface SubflowInvocationItem {
  id: string;
  project_id?: string | null;
  parent_run_id: string;
  parent_node_id: string;
  parent_attempt: number;
  source_kind: "static_node" | "dynamic_agent" | "manager" | string;
  child_workflow_key: string;
  child_version_pin?: number | null;
  child_run_id: string;
  wait_and_resume: boolean;
  on_failure: "fail" | "fallback_approval" | "continue_with_error" | string;
  sandbox_policy: "isolate" | "share_parent" | "seed_from_parent" | string;
  output_mapping: Record<string, string>;
  status: "running" | "succeeded" | "failed" | "cancelled" | "fallback_approval" | string;
  result_summary?: Record<string, unknown> | null;
  error_message?: string | null;
  created_at: string;
  resolved_at?: string | null;
  updated_at: string;
}

