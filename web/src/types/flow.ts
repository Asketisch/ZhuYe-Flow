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
}

export interface AgentRoleSpec {
  key: string;
  name: string;
  description?: string;
  prompt?: string;
  rules?: string[];
  skills?: string[];
  mcp_servers?: string[];
  readonly?: boolean;
  default_harness?: string;
  default_model?: string;
  default_effort?: string;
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

export interface NodeExecutionPolicy {
  timeout_secs?: number | null;
  max_retries?: number;
  max_reworks?: number;
  max_runs?: number | null;
  reject_to?: string | null;
}

export interface ArtifactContract {
  name: string;
  path: string;
  media_type?: string | null;
  required: boolean;
}

export interface NodeSpec {
  id: string;
  title: string;
  kind: "task" | "agent" | "approval" | "sub_flow" | "join";
  executor?: string;
  role_ref?: string | null;
  harness?: string | null;
  model?: string | null;
  effort?: string | null;
  node_prompt?: string | null;
  verification?: VerificationGate[];
  prompt?: string;
  assignee_roles?: string[];
  reject_to?: string | null;
  workflow_ref?: string;
  enabled?: boolean;
  config?: Record<string, unknown>;
  inject_variables?: Record<string, unknown>;
  skip_condition?: string | null;
  artifact_outputs?: ArtifactContract[];
  join_rule?: "all_success" | "none_failed_min_one_success" | "any_success";
  policy?: NodeExecutionPolicy;
  ui?: { x: number; y: number } | null;
}

export interface WorkflowIr {
  schema_version: string;
  key: string;
  name: string;
  description: string;
  extends?: string | null;
  defaults: Record<string, unknown>;
  sandbox?: { driver: string; isolated_workspace?: boolean };
  nodes: NodeSpec[];
  edges: EdgeSpec[];
  finally_nodes: NodeSpec[];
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
}

export interface PreflightReport {
  ready: boolean;
  issues: Array<{
    severity: string;
    key: string;
    node_id?: string;
    message: string;
  }>;
}

export interface TokenUsage {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_usd: number;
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
  outputs: Record<string, unknown>;
  error?: string | null;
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
  lock_version: number;
  created_at: string;
}

export interface RunEventRecord {
  seq: number;
  run_id: string;
  node_id?: string | null;
  category: string;
  event_type: string;
  payload: unknown;
  created_at: string;
}
