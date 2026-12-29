import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { RuntimeProfilesCard } from "../components/RuntimeProfilesCard";
import { IconCheck, IconCopy, IconSettings, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type {
  AgentHookSpec,
  AgentRoleRow,
  CredentialSummary,
  McpServerRecord,
  McpServerSpec,
  ProjectMember,
  RepositoryRecord,
  RoleRevisionRecord,
  RuleRecord,
  ScheduleRecord,
  SkillRecord,
  WebhookRecord,
  WorkflowRecord,
} from "../types/flow";
import type { ExecutorCatalogItem } from "../types/flowExt";

interface Props {
  activeProjectId: string | null;
  roles: AgentRoleRow[];
  workflows: WorkflowRecord[];
  repositories: RepositoryRecord[];
  onOpenModelSettings?: (executorId?: string) => void;
  onRefresh: () => void;
}

export function CatalogVaultPage({ activeProjectId, roles, workflows, repositories, onOpenModelSettings, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [subTab, setSubTab] = useState<"catalog" | "repos" | "ops">("catalog");
  const [executors, setExecutors] = useState<ExecutorCatalogItem[]>([]);
  const [probingRoleHarness, setProbingRoleHarness] = useState(false);
  const [credentials, setCredentials] = useState<CredentialSummary[]>([]);
  const [members, setMembers] = useState<ProjectMember[]>([]);
  const [rules, setRules] = useState<RuleRecord[]>([]);
  const [skills, setSkills] = useState<SkillRecord[]>([]);
  const [mcps, setMcps] = useState<McpServerRecord[]>([]);
  const [schedules, setSchedules] = useState<ScheduleRecord[]>([]);
  const [webhooks, setWebhooks] = useState<WebhookRecord[]>([]);
  const [auditLogs, setAuditLogs] = useState<Array<{ id: string; action: string; resource_type: string; created_at: string }>>([]);
  const [roleRevs, setRoleRevs] = useState<{ roleId: string; list: RoleRevisionRecord[] } | null>(null);
  const [probedTools, setProbedTools] = useState<{ name: string; tools: unknown[] } | null>(null);
  const [newWebhookBanner, setNewWebhookBanner] = useState<{ id: string; secret: string } | null>(null);

  // Role states (支持点击就地编辑，并保留 allowed_tools/denied_tools/hooks 不丢失)
  const [roleKey, setRoleKey] = useState("");
  const [roleName, setRoleName] = useState("");
  const [roleDesc, setRoleDesc] = useState("");
  const [rolePrompt, setRolePrompt] = useState("");
  const [roleHarness, setRoleHarness] = useState("");
  const [roleModel, setRoleModel] = useState("");
  const [roleEffort, setRoleEffort] = useState("medium");
  const [roleRulesRaw, setRoleRulesRaw] = useState("");
  const [roleSkillsRaw, setRoleSkillsRaw] = useState("");
  const [roleMcpsRaw, setRoleMcpsRaw] = useState("");
  const [roleAllowedToolsRaw, setRoleAllowedToolsRaw] = useState("");
  const [roleDeniedToolsRaw, setRoleDeniedToolsRaw] = useState("");
  const [roleHooks, setRoleHooks] = useState<AgentHookSpec[]>([]);
  const [roleReadonly, setRoleReadonly] = useState(false);

  // Rule states
  const [ruleKey, setRuleKey] = useState("");
  const [ruleName, setRuleName] = useState("");
  const [rulePriority, setRulePriority] = useState("100");
  const [ruleShared, setRuleShared] = useState(false);
  const [ruleContent, setRuleContent] = useState("");

  // Skill states (保留其他多文件不丢失)
  const [skillKey, setSkillKey] = useState("");
  const [skillName, setSkillName] = useState("");
  const [skillContent, setSkillContent] = useState("");
  const [skillChecklist, setSkillChecklist] = useState("");
  const [skillExtraFiles, setSkillExtraFiles] = useState<Record<string, string>>({});

  // MCP states (支持扁平 Stdio 与 StreamableHttp 双传输协议)
  const [mcpKey, setMcpKey] = useState("");
  const [mcpName, setMcpName] = useState("");
  const [mcpTransport, setMcpTransport] = useState<"stdio" | "streamable_http">("stdio");
  const [mcpCmd, setMcpCmd] = useState("npx");
  const [mcpArgs, setMcpArgs] = useState("-y @modelcontextprotocol/server-filesystem .");
  const [mcpUrl, setMcpUrl] = useState("https://example.com/mcp");
  const [mcpImportJson, setMcpImportJson] = useState('{\n  "demo-stdio": { "command": "echo", "args": ["ok"] }\n}');

  // Repo states (支持就地编辑 + local_path)
  const [editingRepoId, setEditingRepoId] = useState<string | null>(null);
  const [repoName, setRepoName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [repoBranch, setRepoBranch] = useState("main");
  const [repoPrefix, setRepoPrefix] = useState("flow/");
  const [repoCredId, setRepoCredId] = useState("");
  const [repoLocalPath, setRepoLocalPath] = useState("");

  // Ops & Vault states (Webhook 与 Cron 使用独立工作流选择状态)
  const [credScope, setCredScope] = useState<"user_personal" | "project_shared" | "platform_shared">("project_shared");
  const [credKind, setCredKind] = useState("api_key");
  const [credName, setCredName] = useState("");
  const [credSecret, setCredSecret] = useState("");
  const [memberEmail, setMemberEmail] = useState("");
  const [memberRole, setMemberRole] = useState("operator");
  const [cronName, setCronName] = useState("");
  const [cronExpr, setCronExpr] = useState("*/10 * * * *");
  const [cronWfId, setCronWfId] = useState("");
  const [whWfId, setWhWfId] = useState("");
  const [whName, setWhName] = useState("");

  async function loadAll() {
    try {
      const [c, ru, sk, mc, ex] = await Promise.all([
        flowApi.listCredentials(activeProjectId || undefined),
        flowApi.listRules(activeProjectId || undefined),
        flowApi.listSkills(activeProjectId || undefined),
        flowApi.listMcps(activeProjectId || undefined),
        flowExtApi.listExecutorModels(activeProjectId || undefined).catch(() => ({ items: [] })),
      ]);
      setCredentials(c.items);
      setRules(ru.items);
      setSkills(sk.items);
      setMcps(mc.items);
      setExecutors(ex.items || []);
      if (activeProjectId) {
        const [m, sc, wh] = await Promise.all([
          flowApi.listMembers(activeProjectId),
          flowApi.listSchedules(activeProjectId),
          flowApi.listWebhooks(activeProjectId),
        ]);
        setMembers(m.items);
        setSchedules(sc.items);
        setWebhooks(wh.items);
        const al = await flowApi.listAuditLogs(activeProjectId);
        setAuditLogs(al.items.slice(0, 15));
      } else {
        setMembers([]);
        setSchedules([]);
        setWebhooks([]);
        setAuditLogs([]);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  async function runAction(fn: () => Promise<unknown>, okMsg?: string) {
    try {
      await fn();
      if (okMsg) ui.success(okMsg);
      await loadAll();
      onRefresh();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  function populateRoleEditor(r: AgentRoleRow) {
    setRoleKey(r.key);
    setRoleName(r.name);
    setRoleDesc(r.description || "");
    setRolePrompt(r.spec_json.prompt || "");
    setRoleHarness(r.default_harness || r.spec_json.default_harness || "");
    setRoleModel(r.default_model || r.spec_json.default_model || "");
    setRoleEffort(r.spec_json.default_effort || "medium");
    setRoleRulesRaw((r.spec_json.rules || []).join(", "));
    setRoleSkillsRaw((r.spec_json.skills || []).join(", "));
    setRoleMcpsRaw((r.spec_json.mcp_servers || []).join(", "));
    setRoleAllowedToolsRaw((r.spec_json.allowed_tools || []).join(", "));
    setRoleDeniedToolsRaw((r.spec_json.denied_tools || []).join(", "));
    setRoleHooks(r.spec_json.hooks || []);
    setRoleReadonly(Boolean(r.spec_json.readonly));
  }

  async function handleProbeRoleHarness() {
    const hid = roleHarness.trim() || "zhuye";
    setProbingRoleHarness(true);
    try {
      const res = await flowApi.probeHarness(hid, null, activeProjectId);
      if (res.available) {
        ui.success(`${hid} 可用${res.version ? ` (${res.version})` : ""}`);
      } else {
        ui.error(`${hid} 不可用: ${res.error || "未检测到可执行文件"}`);
      }
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setProbingRoleHarness(false);
    }
  }

  const selectedRoleExecutor = executors.find((ex) => ex.id === (roleHarness || "zhuye"));

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
        <button className={`zf-btn ${subTab === "catalog" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("catalog")}>
          Role / Rule / Skill / MCP 资产库
        </button>
        <button className={`zf-btn ${subTab === "repos" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("repos")}>
          Git 仓库配置 ({repositories.length})
        </button>
        <button className={`zf-btn ${subTab === "ops" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("ops")}>
          加密凭据 / 成员 / 触发器
        </button>
      </div>

      {/* SubTab 1: Role + Rule + Skill + MCP */}
      {subTab === "catalog" && (
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(360px, 1fr))", gap: "0.9rem" }}>
          {/* Roles & Revisions */}
          <section className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <h3 style={{ margin: 0 }}>智能体角色 Role ({roles.length})</h3>
              <span style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>点击列表行可编辑</span>
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              <input className="zf-input" placeholder="key (如 reviewer)" value={roleKey} onChange={(e) => setRoleKey(e.target.value)} />
              <input className="zf-input" placeholder="名称" value={roleName} onChange={(e) => setRoleName(e.target.value)} />
              <div style={{ display: "flex", gap: 4 }}>
                {executors.length > 0 ? (
                  <select className="zf-select" value={roleHarness} onChange={(e) => setRoleHarness(e.target.value)}>
                    <option value="">默认 Harness (zhuye)</option>
                    {roleHarness && !executors.some((ex) => ex.id === roleHarness) && (
                      <option value={roleHarness}>{roleHarness}</option>
                    )}
                    {executors.map((ex) => (
                      <option key={ex.id} value={ex.id}>
                        {ex.display_name} ({ex.id}){ex.configured ? " ✓" : ""}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input className="zf-input" placeholder="默认 Harness (zhuye)" value={roleHarness} onChange={(e) => setRoleHarness(e.target.value)} />
                )}
                <button
                  type="button"
                  className="zf-btn"
                  style={{ padding: "0.2rem 0.45rem", fontSize: "0.72rem", flexShrink: 0 }}
                  disabled={probingRoleHarness}
                  onClick={() => void handleProbeRoleHarness()}
                >
                  {probingRoleHarness ? "…" : "探测"}
                </button>
              </div>
              <div>
                <input
                  className="zf-input"
                  list="catalog-role-models"
                  placeholder="默认 Model (如 mock)"
                  value={roleModel}
                  onChange={(e) => setRoleModel(e.target.value)}
                />
                <datalist id="catalog-role-models">
                  {(selectedRoleExecutor?.models ?? []).map((m) => (
                    <option key={m.id} value={m.id}>{m.label}</option>
                  ))}
                </datalist>
              </div>
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 110px auto", gap: 6, alignItems: "center" }}>
              <input className="zf-input" placeholder="角色描述" value={roleDesc} onChange={(e) => setRoleDesc(e.target.value)} />
              <select className="zf-select" value={roleEffort} onChange={(e) => setRoleEffort(e.target.value)}>
                <option value="low">low</option>
                <option value="medium">medium</option>
                <option value="high">high</option>
                <option value="max">max</option>
              </select>
              <label style={{ display: "flex", gap: 4, fontSize: "0.76rem", alignItems: "center" }}>
                <input type="checkbox" checked={roleReadonly} onChange={(e) => setRoleReadonly(e.target.checked)} /> 只读
              </label>
            </div>
            <input className="zf-input" placeholder="绑定 Rules key (逗号分隔)" value={roleRulesRaw} onChange={(e) => setRoleRulesRaw(e.target.value)} />
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              <input className="zf-input" placeholder="绑定 Skills (逗号分隔)" value={roleSkillsRaw} onChange={(e) => setRoleSkillsRaw(e.target.value)} />
              <input className="zf-input" placeholder="绑定 MCPs (逗号分隔)" value={roleMcpsRaw} onChange={(e) => setRoleMcpsRaw(e.target.value)} />
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              <input className="zf-input" placeholder="工具白名单 allowed_tools (逗号分隔)" value={roleAllowedToolsRaw} onChange={(e) => setRoleAllowedToolsRaw(e.target.value)} />
              <input className="zf-input" placeholder="工具黑名单 denied_tools (逗号分隔)" value={roleDeniedToolsRaw} onChange={(e) => setRoleDeniedToolsRaw(e.target.value)} />
            </div>
            {roleHooks.length > 0 && (
              <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
                已保留角色生命周期 Hooks: {roleHooks.length} 条（{roleHooks.map((h) => `${h.event}:${h.name}`).join(", ")}）
              </div>
            )}
            <textarea className="zf-textarea" rows={3} placeholder="系统角色提示词 (Task Book)..." value={rolePrompt} onChange={(e) => setRolePrompt(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(
                  () =>
                    flowApi.saveRole(activeProjectId, {
                      key: roleKey.trim(),
                      name: roleName.trim(),
                      description: roleDesc.trim(),
                      prompt: rolePrompt,
                      default_harness: roleHarness.trim() || undefined,
                      default_model: roleModel.trim() || undefined,
                      default_effort: roleEffort,
                      readonly: roleReadonly,
                      rules: roleRulesRaw.split(",").map((s) => s.trim()).filter(Boolean),
                      skills: roleSkillsRaw.split(",").map((s) => s.trim()).filter(Boolean),
                      mcp_servers: roleMcpsRaw.split(",").map((s) => s.trim()).filter(Boolean),
                      allowed_tools: roleAllowedToolsRaw.split(",").map((s) => s.trim()).filter(Boolean),
                      denied_tools: roleDeniedToolsRaw.split(",").map((s) => s.trim()).filter(Boolean),
                      hooks: roleHooks,
                    }),
                  "角色规范已保存并创建新版本",
                )
              }
            >
              保存角色 Role
            </button>
            {roles.map((r) => (
              <div key={r.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span style={{ cursor: "pointer" }} onClick={() => populateRoleEditor(r)}>
                  <strong>{r.name}</strong> ({r.key}) {r.is_builtin && <span className="zf-badge">内置</span>}
                </span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button className="zf-btn" style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }} onClick={() => populateRoleEditor(r)}>
                    编辑
                  </button>
                  <button
                    className="zf-btn"
                    style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }}
                    onClick={() => void flowApi.listRoleRevisions(r.id).then((res) => setRoleRevs({ roleId: r.id, list: res.items })).catch((e) => ui.error(String(e)))}
                  >
                    版本
                  </button>
                  {!r.is_builtin && (
                    <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteRole(r.id), "角色已删除")}>
                      <IconTrash size={12} />
                    </button>
                  )}
                </div>
              </div>
            ))}
            {roleRevs && (
              <div style={{ fontSize: "0.78rem", background: "var(--bg-subtle)", padding: "0.55rem", borderRadius: 6, display: "grid", gap: 4 }}>
                <div style={{ display: "flex", justifyContent: "space-between" }}>
                  <strong>历史修订 ({roleRevs.list.length})</strong>
                  <button className="zf-btn" style={{ padding: "0.1rem 0.4rem", fontSize: 11 }} onClick={() => setRoleRevs(null)}>关闭</button>
                </div>
                {roleRevs.list.map((rev) => (
                  <div key={rev.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span>v{rev.revision} · {rev.summary}</span>
                    <button
                      className="zf-btn"
                      style={{ padding: "0.15rem 0.45rem", fontSize: 11 }}
                      onClick={() => runAction(() => flowApi.restoreRoleRevision(roleRevs.roleId, rev.revision), `已恢复 v${rev.revision}`)}
                    >
                      恢复
                    </button>
                  </div>
                ))}
              </div>
            )}
          </section>

          {/* Rules */}
          <section className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>工程规则 Rule ({rules.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 75px auto", gap: 6, alignItems: "center" }}>
              <input className="zf-input" placeholder="key" value={ruleKey} onChange={(e) => setRuleKey(e.target.value)} />
              <input className="zf-input" placeholder="名称" value={ruleName} onChange={(e) => setRuleName(e.target.value)} />
              <input className="zf-input" type="number" value={rulePriority} onChange={(e) => setRulePriority(e.target.value)} />
              <label style={{ display: "flex", gap: 4, fontSize: "0.75rem" }}>
                <input type="checkbox" checked={ruleShared} onChange={(e) => setRuleShared(e.target.checked)} /> 共享
              </label>
            </div>
            <textarea className="zf-textarea" rows={3} placeholder="规则正文..." value={ruleContent} onChange={(e) => setRuleContent(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(
                  () =>
                    flowApi.saveRule(activeProjectId, {
                      key: ruleKey.trim(),
                      name: ruleName.trim(),
                      priority: Number(rulePriority) || 100,
                      shared: ruleShared,
                      content: ruleContent,
                    }),
                  "Rule 已保存",
                )
              }
            >
              保存 Rule
            </button>
            {rules.map((rl) => (
              <div key={rl.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span
                  style={{ cursor: "pointer" }}
                  onClick={() => {
                    setRuleKey(rl.key);
                    setRuleName(rl.name);
                    setRulePriority(String(rl.priority));
                    setRuleShared(rl.shared);
                    setRuleContent(rl.content);
                  }}
                >
                  [{rl.priority}] <strong>{rl.name}</strong> ({rl.key})
                </span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }}
                    onClick={() => {
                      setRuleKey(rl.key);
                      setRuleName(rl.name);
                      setRulePriority(String(rl.priority));
                      setRuleShared(rl.shared);
                      setRuleContent(rl.content);
                    }}
                  >
                    编辑
                  </button>
                  <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteRule(rl.id), "Rule 已删除")}>
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
          </section>

          {/* Skills */}
          <section className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>技能包 Skill ({skills.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              <input className="zf-input" placeholder="skill key" value={skillKey} onChange={(e) => setSkillKey(e.target.value)} />
              <input className="zf-input" placeholder="名称" value={skillName} onChange={(e) => setSkillName(e.target.value)} />
            </div>
            <textarea className="zf-textarea" rows={3} placeholder="SKILL.md 正文..." value={skillContent} onChange={(e) => setSkillContent(e.target.value)} />
            <textarea className="zf-textarea" rows={2} placeholder="附加 references/checklist.md（可选）" value={skillChecklist} onChange={(e) => setSkillChecklist(e.target.value)} />
            {Object.keys(skillExtraFiles).length > 0 && (
              <div style={{ fontSize: "0.74rem", color: "var(--text-muted)" }}>
                已保留其余附加文件: {Object.keys(skillExtraFiles).join(", ")}
              </div>
            )}
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(() => {
                  const files: Record<string, string> = { ...skillExtraFiles };
                  if (skillChecklist.trim()) {
                    files["references/checklist.md"] = skillChecklist;
                  } else {
                    delete files["references/checklist.md"];
                  }
                  return flowApi.saveSkill(activeProjectId, {
                    key: skillKey.trim(),
                    name: skillName.trim(),
                    content: skillContent,
                    files,
                  });
                }, "Skill 已保存")
              }
            >
              保存 Skill
            </button>
            {skills.map((s) => {
              const selectSkill = () => {
                setSkillKey(s.key);
                setSkillName(s.name);
                setSkillContent(s.content);
                const allFiles = { ...(s.files_json || {}) };
                setSkillChecklist(allFiles["references/checklist.md"] || "");
                delete allFiles["references/checklist.md"];
                setSkillExtraFiles(allFiles);
              };
              return (
              <div key={s.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span style={{ cursor: "pointer" }} onClick={selectSkill}>
                  <strong>{s.name}</strong> ({s.key})
                </span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }}
                    onClick={selectSkill}
                  >
                    编辑
                  </button>
                  {!s.is_builtin && (
                    <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteSkill(s.id), "Skill 已删除")}>
                      <IconTrash size={12} />
                    </button>
                  )}
                </div>
              </div>
              );
            })}
          </section>

          {/* MCP Servers & Probe */}
          <section className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>MCP 服务 ({mcps.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 130px", gap: 6 }}>
              <input className="zf-input" placeholder="单条 key (如 local-fs)" value={mcpKey} onChange={(e) => setMcpKey(e.target.value)} />
              <input className="zf-input" placeholder="名称" value={mcpName} onChange={(e) => setMcpName(e.target.value)} />
              <select className="zf-select" value={mcpTransport} onChange={(e) => setMcpTransport(e.target.value as "stdio" | "streamable_http")}>
                <option value="stdio">stdio</option>
                <option value="streamable_http">streamable_http</option>
              </select>
            </div>
            {mcpTransport === "stdio" ? (
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                <input className="zf-input" placeholder="command (npx)" value={mcpCmd} onChange={(e) => setMcpCmd(e.target.value)} />
                <input className="zf-input" placeholder="args (空格分隔)" value={mcpArgs} onChange={(e) => setMcpArgs(e.target.value)} />
              </div>
            ) : (
              <input className="zf-input" placeholder="Streamable HTTP URL (https://...)" value={mcpUrl} onChange={(e) => setMcpUrl(e.target.value)} />
            )}
            <button
              className="zf-btn"
              onClick={() => {
                if (!mcpKey.trim()) return;
                const spec: McpServerSpec =
                  mcpTransport === "stdio"
                    ? {
                        key: mcpKey.trim(),
                        name: mcpName.trim() || mcpKey.trim(),
                        transport: "stdio",
                        command: mcpCmd.trim(),
                        args: mcpArgs.split(/\s+/).filter(Boolean),
                        env: {},
                      }
                    : {
                        key: mcpKey.trim(),
                        name: mcpName.trim() || mcpKey.trim(),
                        transport: "streamable_http",
                        url: mcpUrl.trim(),
                        headers: {},
                      };
                void runAction(() => flowApi.saveMcp(activeProjectId, spec), "MCP 服务已保存");
              }}
            >
              保存 {mcpTransport === "stdio" ? "Stdio" : "HTTP"} MCP
            </button>

            <textarea
              className="zf-textarea"
              rows={3}
              style={{ fontFamily: "var(--font-mono)", fontSize: "0.75rem" }}
              value={mcpImportJson}
              onChange={(e) => setMcpImportJson(e.target.value)}
            />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(() => {
                  const parsed = JSON.parse(mcpImportJson) as Record<string, unknown>;
                  return flowApi.importMcps(activeProjectId, parsed);
                }, "已批量导入 MCP 配置")
              }
            >
              批量 JSON 导入 (mcpServers)
            </button>
            {mcps.map((m) => (
              <div key={m.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{m.name}</strong> ({m.transport})</span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    style={{ padding: "0.18rem 0.45rem", fontSize: "0.74rem" }}
                    onClick={() =>
                      void flowApi
                        .probeMcp(m.id)
                        .then((r) => {
                          setProbedTools({ name: m.name, tools: r.tools || [] });
                          ui.success(`探测成功，发现 ${r.tools_count} 个工具`);
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    探测
                  </button>
                  <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteMcp(m.id), "MCP 已删除")}>
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
            {probedTools && (
              <div style={{ background: "var(--bg-subtle)", padding: 8, borderRadius: 6, fontSize: "0.76rem" }}>
                <div style={{ display: "flex", justifyContent: "space-between", marginBottom: 4 }}>
                  <strong>{probedTools.name} 暴露工具 ({probedTools.tools.length})</strong>
                  <button className="zf-btn" style={{ padding: "0.1rem 0.4rem", fontSize: 11 }} onClick={() => setProbedTools(null)}>关闭</button>
                </div>
                <pre style={{ margin: 0, maxHeight: 160, overflow: "auto" }}>{JSON.stringify(probedTools.tools, null, 2)}</pre>
              </div>
            )}
          </section>

          <RuntimeProfilesCard activeProjectId={activeProjectId} />
        </div>
      )}

      {/* SubTab 2: Git Repositories */}
      {subTab === "repos" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>{editingRepoId ? "编辑项目 Git 仓库" : "绑定项目 Git 代码仓库"}</h3>
            {editingRepoId && (
              <button className="zf-btn" onClick={() => { setEditingRepoId(null); setRepoName(""); setRepoUrl(""); setRepoLocalPath(""); }}>
                取消编辑
              </button>
            )}
          </div>
          {!activeProjectId ? (
            <div style={{ color: "var(--text-muted)" }}>请先选择项目空间</div>
          ) : (
            <>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1.5fr 1fr", gap: 8 }}>
                <input className="zf-input" placeholder="仓库简称" value={repoName} onChange={(e) => setRepoName(e.target.value)} />
                <input className="zf-input" placeholder="Git URL (https://... 或 file:///...)" value={repoUrl} onChange={(e) => setRepoUrl(e.target.value)} />
                <input className="zf-input" placeholder="本地路径镜像 local_path (可选)" value={repoLocalPath} onChange={(e) => setRepoLocalPath(e.target.value)} />
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "130px 130px 1fr auto", gap: 8 }}>
                <input className="zf-input" placeholder="默认分支" value={repoBranch} onChange={(e) => setRepoBranch(e.target.value)} />
                <input className="zf-input" placeholder="工作分支前缀" value={repoPrefix} onChange={(e) => setRepoPrefix(e.target.value)} />
                <select className="zf-select" value={repoCredId} onChange={(e) => setRepoCredId(e.target.value)}>
                  <option value="">无凭据 (公开或本地仓库)</option>
                  {credentials.map((c) => (
                    <option key={c.id} value={c.id}>{c.name} ({c.scope})</option>
                  ))}
                </select>
                <button
                  className="zf-btn zf-btn-primary"
                  onClick={() =>
                    runAction(
                      () =>
                        flowApi.saveRepository(activeProjectId, {
                          id: editingRepoId,
                          name: repoName.trim() || undefined,
                          repo_url: repoUrl.trim(),
                          default_branch: repoBranch.trim(),
                          work_branch_prefix: repoPrefix.trim(),
                          credential_id: repoCredId || null,
                          local_path: repoLocalPath.trim() || null,
                        }),
                      "仓库配置已保存",
                    ).then(() => {
                      setEditingRepoId(null);
                      setRepoName("");
                      setRepoUrl("");
                      setRepoLocalPath("");
                    })
                  }
                >
                  保存仓库
                </button>
              </div>
              {repositories.map((rp) => (
                <div key={rp.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", borderBottom: "1px solid var(--border-subtle)", padding: "0.45rem 0", fontSize: "0.84rem", gap: 8, flexWrap: "wrap" }}>
                  <div>
                    <strong>{rp.name}</strong> · <code>{rp.repo_url}</code> · 分支 {rp.default_branch}
                    {rp.local_path && <span className="zf-badge" style={{ marginLeft: 6 }}>local: {rp.local_path}</span>}
                  </div>
                  <div style={{ display: "flex", gap: 6 }}>
                    <button
                      className="zf-btn"
                      onClick={() => {
                        setEditingRepoId(rp.id);
                        setRepoName(rp.name);
                        setRepoUrl(rp.repo_url);
                        setRepoBranch(rp.default_branch);
                        setRepoPrefix(rp.work_branch_prefix);
                        setRepoCredId(rp.credential_id || "");
                        setRepoLocalPath(rp.local_path || "");
                      }}
                    >
                      编辑
                    </button>
                    <button
                      className="zf-btn"
                      onClick={() =>
                        void flowApi
                          .verifyRepository(rp.id)
                          .then((v) => ui.info(v.ok ? `连通正常：HEAD=${v.head_sha?.slice(0, 8) || v.branch}` : "验证失败"))
                          .catch((e) => ui.error(String(e)))
                      }
                    >
                      连通验证
                    </button>
                    <button className="zf-btn zf-btn-danger" onClick={() => runAction(() => flowApi.deleteRepository(rp.id), "仓库已移除")}>
                      <IconTrash size={12} />
                    </button>
                  </div>
                </div>
              ))}
            </>
          )}
        </div>
      )}

      {/* SubTab 3: Vault + Members + Crons + Webhooks */}
      {subTab === "ops" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.9rem" }}>
          <section className="zf-card" style={{ display: "grid", gap: "0.65rem", alignContent: "start" }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <h3 style={{ margin: 0 }}>三级加密凭据 Vault ({credentials.length})</h3>
              {onOpenModelSettings && (
                <button
                  type="button"
                  className="zf-btn"
                  style={{ padding: "0.2rem 0.5rem", fontSize: "0.74rem" }}
                  onClick={() => onOpenModelSettings()}
                >
                  <IconSettings size={13} /> 模型与端点设置
                </button>
              )}
            </div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
              <select className="zf-select" value={credScope} onChange={(e) => setCredScope(e.target.value as typeof credScope)}>
                <option value="project_shared">project_shared</option>
                <option value="user_personal">user_personal</option>
                <option value="platform_shared">platform_shared</option>
              </select>
              <select className="zf-select" value={credKind} onChange={(e) => setCredKind(e.target.value)}>
                <option value="api_key">api_key</option>
                <option value="git_token">git_token</option>
                <option value="ssh_key">ssh_key</option>
                <option value="webhook_secret">webhook_secret</option>
                <option value="custom">custom</option>
              </select>
            </div>
            <input className="zf-input" placeholder="凭据名称 (如 OPENAI_API_KEY)" value={credName} onChange={(e) => setCredName(e.target.value)} />
            <input className="zf-input" type="password" placeholder="密钥明文 (AES-256-GCM 密封)" value={credSecret} onChange={(e) => setCredSecret(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(() =>
                  flowApi.createCredential({
                    scope: credScope,
                    project_id: credScope === "project_shared" ? activeProjectId : null,
                    name: credName.trim(),
                    kind: credKind,
                    secret_value: credSecret,
                  }),
                  "凭据已密封入库",
                ).then(() => {
                  setCredName("");
                  setCredSecret("");
                })
              }
            >
              安全密封存入
            </button>
            {credentials.map((c) => (
              <div key={c.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{c.name}</strong> ({c.kind}) · {c.masked_preview}</span>
                <button className="zf-btn zf-btn-danger" style={{ padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteCredential(c.id), "凭据已移除")}>
                  <IconTrash size={12} />
                </button>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>项目成员 RBAC ({members.length})</h3>
            <div style={{ display: "flex", gap: 6 }}>
              <input className="zf-input" placeholder="成员邮箱" value={memberEmail} onChange={(e) => setMemberEmail(e.target.value)} />
              <select className="zf-select" style={{ width: 130 }} value={memberRole} onChange={(e) => setMemberRole(e.target.value)}>
                <option value="owner">owner</option>
                <option value="maintainer">maintainer</option>
                <option value="operator">operator</option>
                <option value="viewer">viewer</option>
              </select>
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId}
                onClick={() =>
                  activeProjectId &&
                  runAction(() => flowApi.upsertMember(activeProjectId, memberEmail.trim(), memberRole), "成员权限已更新")
                }
              >
                指派
              </button>
            </div>
            {members.map((m) => (
              <div key={m.user_id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.28rem 0" }}>
                <span>{m.display_name} ({m.email})</span>
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <span className="zf-badge">{m.role}</span>
                  {activeProjectId && (
                    <button
                      className="zf-btn zf-btn-danger"
                      style={{ padding: "0.18rem 0.45rem" }}
                      onClick={() => runAction(() => flowApi.removeMember(activeProjectId, m.user_id), "已移除成员")}
                    >
                      <IconTrash size={12} />
                    </button>
                  )}
                </div>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>工作流 Cron 调度 ({schedules.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: 6 }}>
              <select className="zf-select" value={cronWfId} onChange={(e) => setCronWfId(e.target.value)}>
                <option value="">选择工作流</option>
                {workflows.map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}
              </select>
              <input className="zf-input" placeholder="调度名" value={cronName} onChange={(e) => setCronName(e.target.value)} />
              <input className="zf-input" value={cronExpr} onChange={(e) => setCronExpr(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId || !cronWfId}
                onClick={() =>
                  activeProjectId &&
                  runAction(() => flowApi.createSchedule(activeProjectId, cronWfId, cronName.trim(), cronExpr.trim()), "定时调度已创建")
                }
              >
                创建
              </button>
            </div>
            {schedules.map((s) => (
              <div key={s.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{s.name}</strong> <code>{s.cron_expr}</code> <span className="zf-badge">{s.enabled ? "启用" : "停用"}</span></span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button className="zf-btn" onClick={() => activeProjectId && runAction(() => flowApi.toggleSchedule(activeProjectId, s.id, !s.enabled))}>
                    {s.enabled ? "停用" : "启用"}
                  </button>
                  <button className="zf-btn" onClick={() => activeProjectId && runAction(() => flowApi.runScheduleNow(activeProjectId, s.id), "已立即触发")}>
                    立即跑
                  </button>
                  <button className="zf-btn zf-btn-danger" onClick={() => activeProjectId && runAction(() => flowApi.deleteSchedule(activeProjectId, s.id), "调度已删除")}>
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem", alignContent: "start" }}>
            <h3 style={{ margin: 0 }}>Webhooks ({webhooks.length}) & 审计记录</h3>
            <div style={{ display: "flex", gap: 6 }}>
              <select className="zf-select" value={whWfId} onChange={(e) => setWhWfId(e.target.value)}>
                <option value="">选择工作流</option>
                {workflows.map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}
              </select>
              <input className="zf-input" placeholder="Webhook 名" value={whName} onChange={(e) => setWhName(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                disabled={!activeProjectId || !whWfId}
                onClick={async () => {
                  if (!activeProjectId || !whWfId || !whName.trim()) return;
                  try {
                    const created = await flowApi.createWebhook(activeProjectId, whWfId, whName.trim());
                    setWhName("");
                    setNewWebhookBanner({ id: created.webhook.id, secret: created.secret });
                    ui.success("Webhook 已创建，请妥善保存签名密钥");
                    await loadAll();
                  } catch (e) {
                    ui.error(String(e));
                  }
                }}
              >
                <IconCheck size={13} /> 生成 Webhook
              </button>
            </div>
            {newWebhookBanner && (
              <div style={{ padding: 8, borderRadius: 6, background: "var(--accent-amber-soft)", border: "1px solid var(--accent-amber)", fontSize: "0.77rem", display: "grid", gap: 4 }}>
                <div style={{ display: "flex", justifyContent: "space-between" }}>
                  <strong>一次性 Webhook 密钥（关闭后不再显示）</strong>
                  <button
                    className="zf-btn"
                    style={{ padding: "0.1rem 0.45rem", fontSize: 11 }}
                    onClick={() => {
                      navigator.clipboard?.writeText(newWebhookBanner.secret).catch(() => {});
                      ui.success("已复制密钥");
                    }}
                  >
                    <IconCopy size={11} /> 复制 Secret
                  </button>
                </div>
                <code>POST /api/v1/webhooks/{newWebhookBanner.id}/trigger</code>
                <code>X-ZhuYe-Flow-Secret: {newWebhookBanner.secret}</code>
              </div>
            )}
            {webhooks.map((wh) => (
              <div key={wh.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem" }}>
                <span><strong>{wh.name}</strong> ({wh.id.slice(0, 8)})</span>
                <button className="zf-btn zf-btn-danger" onClick={() => activeProjectId && runAction(() => flowApi.deleteWebhook(activeProjectId, wh.id), "Webhook 已删除")}>
                  <IconTrash size={12} />
                </button>
              </div>
            ))}
            <div style={{ maxHeight: 160, overflowY: "auto", fontSize: "0.75rem", color: "var(--text-muted)", borderTop: "1px solid var(--border-subtle)", paddingTop: 6 }}>
              {auditLogs.map((a) => (
                <div key={a.id}>[{new Date(a.created_at).toLocaleTimeString()}] {a.action} · {a.resource_type}</div>
              ))}
            </div>
          </section>
        </div>
      )}
    </div>
  );
}
