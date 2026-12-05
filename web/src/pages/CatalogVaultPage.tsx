import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import type {
  AgentRoleRow,
  CredentialSummary,
  McpServerRecord,
  ProjectMember,
  RepositoryRecord,
  RoleRevisionRecord,
  RuleRecord,
  ScheduleRecord,
  SkillRecord,
  WebhookRecord,
  WorkflowRecord,
} from "../types/flow";

interface Props {
  activeProjectId: string | null;
  roles: AgentRoleRow[];
  workflows: WorkflowRecord[];
  repositories: RepositoryRecord[];
  onRefresh: () => void;
}

export function CatalogVaultPage({ activeProjectId, roles, workflows, repositories, onRefresh }: Props) {
  const [subTab, setSubTab] = useState<"catalog" | "repos" | "ops">("catalog");
  const [credentials, setCredentials] = useState<CredentialSummary[]>([]);
  const [members, setMembers] = useState<ProjectMember[]>([]);
  const [rules, setRules] = useState<RuleRecord[]>([]);
  const [skills, setSkills] = useState<SkillRecord[]>([]);
  const [mcps, setMcps] = useState<McpServerRecord[]>([]);
  const [schedules, setSchedules] = useState<ScheduleRecord[]>([]);
  const [webhooks, setWebhooks] = useState<WebhookRecord[]>([]);
  const [auditLogs, setAuditLogs] = useState<Array<{ id: string; action: string; resource_type: string; created_at: string }>>([]);
  const [roleRevs, setRoleRevs] = useState<{ roleId: string; list: RoleRevisionRecord[] } | null>(null);

  // Role & Rule & Skill & MCP states
  const [roleKey, setRoleKey] = useState("");
  const [roleName, setRoleName] = useState("");
  const [rolePrompt, setRolePrompt] = useState("");
  const [roleRulesRaw, setRoleRulesRaw] = useState("");

  const [ruleKey, setRuleKey] = useState("");
  const [ruleName, setRuleName] = useState("");
  const [rulePriority, setRulePriority] = useState("100");
  const [ruleContent, setRuleContent] = useState("");

  const [skillKey, setSkillKey] = useState("");
  const [skillName, setSkillName] = useState("");
  const [skillContent, setSkillContent] = useState("");
  const [mcpImportJson, setMcpImportJson] = useState('{\n  "demo-stdio": { "command": "echo", "args": ["ok"] }\n}');

  // Repo state
  const [repoName, setRepoName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [repoBranch, setRepoBranch] = useState("main");
  const [repoPrefix, setRepoPrefix] = useState("flow/");
  const [repoCredId, setRepoCredId] = useState("");

  // Ops & Vault
  const [credScope, setCredScope] = useState<"user_personal" | "project_shared" | "platform_shared">("project_shared");
  const [credName, setCredName] = useState("");
  const [credSecret, setCredSecret] = useState("");
  const [memberEmail, setMemberEmail] = useState("");
  const [memberRole, setMemberRole] = useState("operator");
  const [cronName, setCronName] = useState("");
  const [cronExpr, setCronExpr] = useState("*/10 * * * *");
  const [cronWfId, setCronWfId] = useState("");
  const [whName, setWhName] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function loadAll() {
    try {
      const [c, ru, sk, mc] = await Promise.all([
        flowApi.listCredentials(activeProjectId || undefined),
        flowApi.listRules(activeProjectId || undefined),
        flowApi.listSkills(activeProjectId || undefined),
        flowApi.listMcps(activeProjectId || undefined),
      ]);
      setCredentials(c.items);
      setRules(ru.items);
      setSkills(sk.items);
      setMcps(mc.items);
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
      }
    } catch {
      // 忽略权限不足时的审计查询错误
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  async function runAction(fn: () => Promise<unknown>, okText?: string) {
    setMsg(null);
    try {
      await fn();
      if (okText) setMsg(okText);
      await loadAll();
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
        <button className={`zf-btn ${subTab === "catalog" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("catalog")}>
          Roles / Rules / Skills / MCP 目录
        </button>
        <button className={`zf-btn ${subTab === "repos" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("repos")}>
          Git 代码仓库 ({repositories.length})
        </button>
        <button className={`zf-btn ${subTab === "ops" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("ops")}>
          凭据保险箱 / 成员 / 定时调度
        </button>
      </div>

      {msg && <div className="zf-card" style={{ color: "var(--accent-amber)" }}>{msg}</div>}

      {subTab === "catalog" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem", alignItems: "start" }}>
          <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <h3 style={{ margin: 0 }}>Agent Role 资产 ({roles.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="role key" value={roleKey} onChange={(e) => setRoleKey(e.target.value)} />
              <input className="zf-input" placeholder="角色名" value={roleName} onChange={(e) => setRoleName(e.target.value)} />
              <input className="zf-input" placeholder="绑定规则 keys(逗号)" value={roleRulesRaw} onChange={(e) => setRoleRulesRaw(e.target.value)} />
            </div>
            <textarea className="zf-textarea" rows={2} placeholder="角色提示词模板" value={rolePrompt} onChange={(e) => setRolePrompt(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(async () => {
                  await flowApi.saveRole(activeProjectId, {
                    key: roleKey.trim(),
                    name: roleName.trim(),
                    prompt: rolePrompt,
                    rules: roleRulesRaw.split(",").map((s) => s.trim()).filter(Boolean),
                    default_harness: "zhuye",
                  });
                  setRoleKey("");
                  setRoleName("");
                  setRolePrompt("");
                  setRoleRulesRaw("");
                }, "角色已保存")
              }
            >
              保存角色
            </button>
            {roles.map((r) => (
              <div key={r.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.35rem 0" }}>
                <span><strong>{r.name}</strong> ({r.key})</span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }}
                    onClick={() => flowApi.listRoleRevisions(r.id).then((d) => setRoleRevs({ roleId: r.id, list: d.items }))}
                  >
                    版本
                  </button>
                  {!r.is_builtin && (
                    <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteRole(r.id), "角色已删除")}>
                      删除
                    </button>
                  )}
                </div>
              </div>
            ))}
            {roleRevs && (
              <div style={{ padding: "0.5rem", background: "var(--bg-canvas)", borderRadius: "var(--radius-sm)", fontSize: "0.78rem", display: "grid", gap: 4 }}>
                <strong>历史版本列表 ({roleRevs.list.length})</strong>
                {roleRevs.list.map((rev) => (
                  <div key={rev.id} style={{ display: "flex", justifyContent: "space-between" }}>
                    <span>v{rev.revision} · {rev.summary}</span>
                    <button className="zf-btn" style={{ fontSize: "0.72rem", padding: "0.15rem 0.4rem" }} onClick={() => runAction(() => flowApi.restoreRoleRevision(roleRevs.roleId, rev.revision), `已恢复至 v${rev.revision}`)}>
                      恢复
                    </button>
                  </div>
                ))}
              </div>
            )}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <h3 style={{ margin: 0 }}>工程规则 Rules ({rules.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 80px", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="rule key" value={ruleKey} onChange={(e) => setRuleKey(e.target.value)} />
              <input className="zf-input" placeholder="规则名称" value={ruleName} onChange={(e) => setRuleName(e.target.value)} />
              <input className="zf-input" type="number" value={rulePriority} onChange={(e) => setRulePriority(e.target.value)} placeholder="优先级" />
            </div>
            <textarea className="zf-textarea" rows={2} placeholder="规则约束正文（注入所有绑定该规则的 Agent Prompt）" value={ruleContent} onChange={(e) => setRuleContent(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(async () => {
                  await flowApi.saveRule(activeProjectId, {
                    key: ruleKey.trim(),
                    name: ruleName.trim(),
                    content: ruleContent,
                    priority: Number(rulePriority) || 100,
                    shared: activeProjectId === null,
                  });
                  setRuleKey("");
                  setRuleName("");
                  setRuleContent("");
                }, "规则已保存")
              }
            >
              保存规则
            </button>
            {rules.map((r) => (
              <div key={r.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.35rem 0" }}>
                <span><strong>{r.name}</strong> ({r.key}) · P{r.priority}</span>
                {!r.is_builtin && (
                  <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteRule(r.id), "规则已删除")}>
                    删除
                  </button>
                )}
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <h3 style={{ margin: 0 }}>Skills 技能包 ({skills.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="skill key" value={skillKey} onChange={(e) => setSkillKey(e.target.value)} />
              <input className="zf-input" placeholder="技能名称" value={skillName} onChange={(e) => setSkillName(e.target.value)} />
            </div>
            <textarea className="zf-textarea" rows={2} placeholder="SKILL.md 正文内容" value={skillContent} onChange={(e) => setSkillContent(e.target.value)} />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(async () => {
                  await flowApi.saveSkill(activeProjectId, { key: skillKey.trim(), name: skillName.trim(), content: skillContent });
                  setSkillKey("");
                  setSkillName("");
                  setSkillContent("");
                }, "技能已保存")
              }
            >
              保存技能
            </button>
            {skills.map((s) => (
              <div key={s.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{s.name}</strong> ({s.key})</span>
                <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteSkill(s.id), "技能已删除")}>
                  删除
                </button>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
            <h3 style={{ margin: 0 }}>MCP Servers 批量导入与在线探针 ({mcps.length})</h3>
            <textarea
              className="zf-textarea"
              rows={3}
              style={{ fontFamily: "ui-monospace, monospace", fontSize: "0.78rem" }}
              value={mcpImportJson}
              onChange={(e) => setMcpImportJson(e.target.value)}
            />
            <button
              className="zf-btn zf-btn-primary"
              onClick={() =>
                runAction(async () => {
                  const parsed = JSON.parse(mcpImportJson) as Record<string, unknown>;
                  const map = (parsed.mcpServers as Record<string, unknown>) || parsed;
                  await flowApi.importMcps(activeProjectId, map);
                }, "MCP 配置批量导入完成")
              }
            >
              批量导入 JSON
            </button>
            {mcps.map((m) => (
              <div key={m.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{m.name}</strong> ({m.key}) · {m.transport}</span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    className="zf-btn"
                    style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }}
                    onClick={() =>
                      runAction(async () => {
                        const res = await flowApi.probeMcp(m.id);
                        setMsg(`MCP ${m.key} 探针响应成功，发现 ${res.tools_count} 个工具`);
                      })
                    }
                  >
                    Probe
                  </button>
                  <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.72rem", padding: "0.18rem 0.45rem" }} onClick={() => runAction(() => flowApi.deleteMcp(m.id), "MCP 已删除")}>
                    删除
                  </button>
                </div>
              </div>
            ))}
          </section>
        </div>
      )}

      {subTab === "repos" && (
        <section className="zf-card" style={{ display: "grid", gap: "0.75rem" }}>
          <h3 style={{ margin: 0 }}>项目关联 Git 代码仓库注册表</h3>
          {!activeProjectId && <div style={{ color: "var(--status-warning)" }}>请先选择项目空间。</div>}
          <div style={{ display: "grid", gridTemplateColumns: "150px 2fr 120px 110px 170px auto", gap: "0.45rem" }}>
            <input className="zf-input" placeholder="名称(可选)" value={repoName} onChange={(e) => setRepoName(e.target.value)} />
            <input className="zf-input" placeholder="Git URL (https:// / git@... / file://)" value={repoUrl} onChange={(e) => setRepoUrl(e.target.value)} />
            <input className="zf-input" placeholder="默认分支" value={repoBranch} onChange={(e) => setRepoBranch(e.target.value)} />
            <input className="zf-input" placeholder="工作前缀" value={repoPrefix} onChange={(e) => setRepoPrefix(e.target.value)} />
            <select className="zf-select" value={repoCredId} onChange={(e) => setRepoCredId(e.target.value)}>
              <option value="">无鉴权凭据</option>
              {credentials.map((c) => <option key={c.id} value={c.id}>{c.name} ({c.masked_preview})</option>)}
            </select>
            <button
              className="zf-btn zf-btn-primary"
              disabled={!activeProjectId}
              onClick={() =>
                runAction(async () => {
                  await flowApi.saveRepository(activeProjectId!, {
                    name: repoName.trim() || undefined,
                    repo_url: repoUrl.trim(),
                    default_branch: repoBranch.trim() || "main",
                    work_branch_prefix: repoPrefix.trim() || "flow/",
                    credential_id: repoCredId || null,
                  });
                  setRepoName("");
                  setRepoUrl("");
                }, "代码仓库已保存")
              }
            >
              添加仓库
            </button>
          </div>
          {repositories.map((repo) => (
            <div key={repo.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", borderBottom: "1px solid var(--border-subtle)", padding: "0.45rem 0", fontSize: "0.84rem" }}>
              <div>
                <strong>{repo.name}</strong> <span className="zf-badge">{repo.default_branch}</span>{" "}
                <span className="zf-badge">{repo.work_branch_prefix}</span>{" "}
                <span style={{ color: "var(--text-muted)" }}>{repo.repo_url}</span>
              </div>
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  className="zf-btn"
                  onClick={() =>
                    runAction(async () => {
                      const v = await flowApi.verifyRepository(repo.id);
                      setMsg(`仓库 ${repo.name} 验证通过: 分支列表 (${(v.branches || []).length})`);
                    })
                  }
                >
                  验证连通性
                </button>
                <button className="zf-btn zf-btn-danger" onClick={() => runAction(() => flowApi.deleteRepository(repo.id), "仓库已删除")}>
                  删除
                </button>
              </div>
            </div>
          ))}
        </section>
      )}

      {subTab === "ops" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
          <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <h3 style={{ margin: 0 }}>三级加密凭据保险箱</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: "0.45rem" }}>
              <select className="zf-select" value={credScope} onChange={(e) => setCredScope(e.target.value as typeof credScope)}>
                <option value="project_shared">项目共享</option>
                <option value="user_personal">个人私有</option>
                <option value="platform_shared">平台全局</option>
              </select>
              <input className="zf-input" placeholder="变量名 e.g. GITHUB_TOKEN" value={credName} onChange={(e) => setCredName(e.target.value)} />
              <input className="zf-input" type="password" placeholder="密钥正文" value={credSecret} onChange={(e) => setCredSecret(e.target.value)} />
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  runAction(async () => {
                    await flowApi.createCredential({ scope: credScope, project_id: credScope === "project_shared" ? activeProjectId : null, name: credName.trim(), secret_value: credSecret });
                    setCredName("");
                    setCredSecret("");
                  }, "凭据已加密保存")
                }
              >
                存入
              </button>
            </div>
            {credentials.map((c) => (
              <div key={c.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.84rem", padding: "0.35rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                <span><strong>{c.name}</strong> <span className="zf-badge">{c.scope}</span> <span style={{ color: "var(--text-muted)" }}>{c.masked_preview}</span></span>
                <button className="zf-btn zf-btn-danger" onClick={() => runAction(() => flowApi.deleteCredential(c.id))}>删除</button>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <h3 style={{ margin: 0 }}>项目成员 & RBAC 权限</h3>
            <div style={{ display: "flex", gap: "0.45rem" }}>
              <input className="zf-input" placeholder="成员邮箱" value={memberEmail} onChange={(e) => setMemberEmail(e.target.value)} />
              <select className="zf-select" style={{ maxWidth: 140 }} value={memberRole} onChange={(e) => setMemberRole(e.target.value)}>
                <option value="owner">owner</option>
                <option value="maintainer">maintainer</option>
                <option value="operator">operator</option>
                <option value="viewer">viewer</option>
              </select>
              <button className="zf-btn zf-btn-primary" onClick={() => runAction(() => flowApi.upsertMember(activeProjectId!, memberEmail.trim(), memberRole))}>授权</button>
            </div>
            {members.map((m) => (
              <div key={m.user_id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.84rem", padding: "0.3rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                <span>{m.display_name} ({m.email})</span>
                <span className="zf-badge">{m.role}</span>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <h3 style={{ margin: 0 }}>Cron 定时调度 ({schedules.length})</h3>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: "0.4rem" }}>
              <select className="zf-select" value={cronWfId} onChange={(e) => setCronWfId(e.target.value)}>
                <option value="">选择工作流</option>
                {workflows.map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}
              </select>
              <input className="zf-input" placeholder="调度名" value={cronName} onChange={(e) => setCronName(e.target.value)} />
              <input className="zf-input" value={cronExpr} onChange={(e) => setCronExpr(e.target.value)} />
              <button className="zf-btn zf-btn-primary" onClick={() => runAction(() => flowApi.createSchedule(activeProjectId!, cronWfId, cronName.trim(), cronExpr.trim()))}>创建</button>
            </div>
            {schedules.map((s) => (
              <div key={s.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span><strong>{s.name}</strong> <code>{s.cron_expr}</code> <span className="zf-badge">{s.enabled ? "启用" : "停用"}</span></span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button className="zf-btn" onClick={() => runAction(() => flowApi.toggleSchedule(activeProjectId!, s.id))}>切换</button>
                  <button className="zf-btn" onClick={() => runAction(() => flowApi.runScheduleNow(activeProjectId!, s.id), "已立即触发")}>立即跑</button>
                  <button className="zf-btn zf-btn-danger" onClick={() => runAction(() => flowApi.deleteSchedule(activeProjectId!, s.id))}>删</button>
                </div>
              </div>
            ))}
          </section>

          <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
            <h3 style={{ margin: 0 }}>Webhooks ({webhooks.length}) & 审计记录</h3>
            <div style={{ display: "flex", gap: "0.4rem" }}>
              <input className="zf-input" placeholder="Webhook 名称" value={whName} onChange={(e) => setWhName(e.target.value)} />
              <button className="zf-btn zf-btn-primary" disabled={!cronWfId || !activeProjectId} onClick={() => runAction(() => flowApi.createWebhook(activeProjectId!, cronWfId, whName.trim()))}>
                创建 Webhook
              </button>
            </div>
            {webhooks.map((w) => (
              <div key={w.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.8rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.25rem 0" }}>
                <span>{w.name} (#{w.id.slice(0, 8)})</span>
                <button className="zf-btn zf-btn-danger" onClick={() => runAction(() => flowApi.deleteWebhook(activeProjectId!, w.id))}>删除</button>
              </div>
            ))}
            <div style={{ maxHeight: 130, overflowY: "auto", fontSize: "0.76rem", color: "var(--text-muted)" }}>
              {auditLogs.map((a) => (
                <div key={a.id} style={{ padding: "0.2rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                  [{a.action}] {a.resource_type} · {a.created_at.slice(0, 19)}
                </div>
              ))}
            </div>
          </section>
        </div>
      )}
    </div>
  );
}
