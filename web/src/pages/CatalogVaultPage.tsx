import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import type { AgentRoleRow, CredentialSummary, ProjectMember, WorkflowRecord } from "../types/flow";

interface Props {
  activeProjectId: string | null;
  roles: AgentRoleRow[];
  workflows: WorkflowRecord[];
  onRefresh: () => void;
}

export function CatalogVaultPage({ activeProjectId, roles, workflows, onRefresh }: Props) {
  const [credentials, setCredentials] = useState<CredentialSummary[]>([]);
  const [members, setMembers] = useState<ProjectMember[]>([]);
  const [auditLogs, setAuditLogs] = useState<Array<{ id: string; action: string; resource_type: string; created_at: string }>>([]);

  const [credScope, setCredScope] = useState<"user_personal" | "project_shared" | "platform_shared">("project_shared");
  const [credName, setCredName] = useState("");
  const [credSecret, setCredSecret] = useState("");

  const [memberEmail, setMemberEmail] = useState("");
  const [memberRole, setMemberRole] = useState("operator");

  const [roleKey, setRoleKey] = useState("");
  const [roleName, setRoleName] = useState("");
  const [rolePrompt, setRolePrompt] = useState("");

  const [cronName, setCronName] = useState("");
  const [cronExpr, setCronExpr] = useState("*/10 * * * *");
  const [cronWfId, setCronWfId] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  async function loadAll() {
    try {
      const c = await flowApi.listCredentials(activeProjectId || undefined);
      setCredentials(c.items);
      if (activeProjectId) {
        const m = await flowApi.listMembers(activeProjectId);
        setMembers(m.items);
      }
      const al = await flowApi.listAuditLogs(activeProjectId || undefined);
      setAuditLogs(al.items.slice(0, 15));
    } catch {
      // 忽略权限不足时的审计查询错误
    }
  }

  useEffect(() => {
    void loadAll();
  }, [activeProjectId]);

  async function addCredential() {
    if (!credName.trim() || !credSecret) return;
    setMsg(null);
    try {
      await flowApi.createCredential({
        scope: credScope,
        project_id: credScope === "project_shared" ? activeProjectId : null,
        name: credName.trim(),
        secret_value: credSecret,
      });
      setCredName("");
      setCredSecret("");
      await loadAll();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function addMember() {
    if (!activeProjectId || !memberEmail.trim()) return;
    try {
      await flowApi.upsertMember(activeProjectId, memberEmail.trim(), memberRole);
      setMemberEmail("");
      await loadAll();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function saveRole() {
    if (!roleKey.trim() || !roleName.trim()) return;
    try {
      await flowApi.saveRole(activeProjectId, {
        key: roleKey.trim(),
        name: roleName.trim(),
        prompt: rolePrompt,
        default_harness: "zhuye",
      });
      setRoleKey("");
      setRoleName("");
      setRolePrompt("");
      onRefresh();
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  async function addSchedule() {
    if (!activeProjectId || !cronWfId || !cronName.trim()) return;
    try {
      await flowApi.createSchedule(activeProjectId, cronWfId, cronName.trim(), cronExpr.trim());
      setCronName("");
      setMsg("定时调度任务创建成功");
    } catch (e) {
      setMsg(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "1rem" }}>
      {msg && <div className="zf-card" style={{ color: "var(--accent-amber)" }}>{msg}</div>}

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
        <section className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
          <h3 style={{ margin: 0 }}>三级加密凭据保险箱</h3>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: "0.45rem" }}>
            <select
              className="zf-select"
              value={credScope}
              onChange={(e) => setCredScope(e.target.value as typeof credScope)}
            >
              <option value="project_shared">项目共享</option>
              <option value="user_personal">个人私有</option>
              <option value="platform_shared">平台全局</option>
            </select>
            <input
              className="zf-input"
              placeholder="变量名 e.g. GITHUB_TOKEN"
              value={credName}
              onChange={(e) => setCredName(e.target.value)}
            />
            <input
              className="zf-input"
              type="password"
              placeholder="密钥正文"
              value={credSecret}
              onChange={(e) => setCredSecret(e.target.value)}
            />
            <button className="zf-btn zf-btn-primary" onClick={addCredential}>存入</button>
          </div>
          {credentials.map((c) => (
            <div key={c.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.84rem", padding: "0.4rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>
                <strong>{c.name}</strong> <span className="zf-badge">{c.scope}</span>{" "}
                <span style={{ color: "var(--text-muted)" }}>{c.masked_preview}</span>
              </span>
              <button className="zf-btn zf-btn-danger" onClick={() => flowApi.deleteCredential(c.id).then(loadAll)}>
                删除
              </button>
            </div>
          ))}
        </section>

        <section className="zf-card" style={{ display: "grid", gap: "0.7rem" }}>
          <h3 style={{ margin: 0 }}>项目成员与 RBAC 权限</h3>
          <div style={{ display: "flex", gap: "0.45rem" }}>
            <input
              className="zf-input"
              placeholder="成员邮箱"
              value={memberEmail}
              onChange={(e) => setMemberEmail(e.target.value)}
            />
            <select
              className="zf-select"
              style={{ maxWidth: 140 }}
              value={memberRole}
              onChange={(e) => setMemberRole(e.target.value)}
            >
              <option value="owner">owner</option>
              <option value="maintainer">maintainer</option>
              <option value="operator">operator</option>
              <option value="viewer">viewer</option>
            </select>
            <button className="zf-btn zf-btn-primary" onClick={addMember}>授权</button>
          </div>
          {members.map((m) => (
            <div key={m.user_id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.84rem", padding: "0.35rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
              <span>{m.display_name} ({m.email})</span>
              <span className="zf-badge">{m.role}</span>
            </div>
          ))}
        </section>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "1rem" }}>
        <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <h3 style={{ margin: 0 }}>Agent Role 资产目录</h3>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.45rem" }}>
            <input className="zf-input" placeholder="角色 key" value={roleKey} onChange={(e) => setRoleKey(e.target.value)} />
            <input className="zf-input" placeholder="角色名称" value={roleName} onChange={(e) => setRoleName(e.target.value)} />
          </div>
          <textarea className="zf-textarea" rows={2} placeholder="角色系统提示词" value={rolePrompt} onChange={(e) => setRolePrompt(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={saveRole}>保存角色</button>
          <div style={{ display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
            {roles.map((r) => (
              <span key={r.id} className="zf-badge">{r.name} ({r.key})</span>
            ))}
          </div>
        </section>

        <section className="zf-card" style={{ display: "grid", gap: "0.65rem" }}>
          <h3 style={{ margin: 0 }}>Cron 定时任务 & 审计轨迹</h3>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr auto", gap: "0.4rem" }}>
            <select className="zf-select" value={cronWfId} onChange={(e) => setCronWfId(e.target.value)}>
              <option value="">选择工作流</option>
              {workflows.map((w) => <option key={w.id} value={w.id}>{w.name}</option>)}
            </select>
            <input className="zf-input" placeholder="任务名" value={cronName} onChange={(e) => setCronName(e.target.value)} />
            <input className="zf-input" value={cronExpr} onChange={(e) => setCronExpr(e.target.value)} />
            <button className="zf-btn" onClick={addSchedule}>创建</button>
          </div>
          <div style={{ maxHeight: 160, overflowY: "auto", fontSize: "0.78rem", color: "var(--text-muted)" }}>
            {auditLogs.map((a) => (
              <div key={a.id} style={{ padding: "0.25rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                [{a.action}] {a.resource_type} · {a.created_at.slice(0, 19)}
              </div>
            ))}
          </div>
        </section>
      </div>
    </div>
  );
}
