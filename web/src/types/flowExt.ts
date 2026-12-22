export interface ExecutorModelOption {
  id: string;
  label: string;
  reasoning_efforts: string[];
  is_default: boolean;
}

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
  kind: string;
  status: string;
  payload: Record<string, unknown>;
  result: Record<string, unknown>;
  created_at: string;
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
