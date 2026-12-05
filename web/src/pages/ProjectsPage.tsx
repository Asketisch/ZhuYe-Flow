import { useEffect, useMemo, useState } from "react";
import { flowApi } from "../api/client";
import { flowExtApi } from "../api/clientExt";
import { IconCheck, IconPlus, IconSearch, IconTrash } from "../components/ui/Icons";
import { useUiFeedback } from "../components/ui/ToastProvider";
import type { I18nDict } from "../i18n/translations";
import type { ProjectMember, ProjectRecord, RepositoryRecord } from "../types/flow";
import type { ProjectJoinRequestItem } from "../types/flowExt";

interface Props {
  dict: I18nDict;
  activeProjectId: string | null;
  onSelectProject: (id: string) => void;
  onRefresh: () => void;
}

export function ProjectsPage({ dict, activeProjectId, onSelectProject, onRefresh }: Props) {
  const ui = useUiFeedback();
  const [filterMode, setFilterMode] = useState<"mine" | "discover" | "archived">("mine");
  const [searchQ, setSearchQ] = useState("");
  const [list, setList] = useState<ProjectRecord[]>([]);
  const [members, setMembers] = useState<ProjectMember[]>([]);
  const [joinReqs, setJoinReqs] = useState<ProjectJoinRequestItem[]>([]);
  const [repos, setRepos] = useState<RepositoryRecord[]>([]);

  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [desc, setDesc] = useState("");

  const [memberEmail, setMemberEmail] = useState("");
  const [memberRole, setMemberRole] = useState("operator");
  const [joinRole, setJoinRole] = useState("operator");
  const [joinReason, setJoinReason] = useState("");

  async function loadProjects() {
    try {
      const res = await flowApi.listProjects({
        include_archived: filterMode === "archived",
        discover: filterMode === "discover",
      });
      setList(res.items || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function loadActiveDetails() {
    if (!activeProjectId) {
      setMembers([]);
      setJoinReqs([]);
      setRepos([]);
      return;
    }
    try {
      const [m, j, r] = await Promise.all([
        flowApi.listMembers(activeProjectId).catch(() => ({ items: [] })),
        flowExtApi.listJoinRequests(activeProjectId).catch(() => ({ items: [] })),
        flowApi.listRepositories(activeProjectId).catch(() => ({ items: [] })),
      ]);
      setMembers(m.items || []);
      setJoinReqs(j.items || []);
      setRepos(r.items || []);
    } catch {
      // 忽略无权限查看的发现项目详情
    }
  }

  useEffect(() => {
    void loadProjects();
  }, [filterMode]);

  useEffect(() => {
    void loadActiveDetails();
  }, [activeProjectId]);

  const filtered = useMemo(() => {
    const q = searchQ.trim().toLowerCase();
    return list.filter((p) => {
      if (filterMode === "archived" && !p.archived_at) {
        // 含归档视图也展示全部方便对比；只筛选关键词
      }
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.slug.toLowerCase().includes(q) ||
        p.description.toLowerCase().includes(q)
      );
    });
  }, [list, filterMode, searchQ]);

  async function handleCreate() {
    if (!slug.trim() || !name.trim()) {
      ui.error("请填写 Slug 与项目名称");
      return;
    }
    try {
      const created = await flowApi.createProject(slug.trim(), name.trim(), desc.trim());
      setSlug("");
      setName("");
      setDesc("");
      ui.success(`项目「${created.name}」已创建`);
      onSelectProject(created.id);
      onRefresh();
      await loadProjects();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    }
  }

  async function handleArchive(p: ProjectRecord) {
    const ok = await ui.confirm({
      title: "归档项目空间",
      message: `确定归档「${p.name}」？归档后可在“包含已归档”视图随时恢复。`,
      danger: true,
    });
    if (!ok) return;
    try {
      await flowExtApi.archiveProject(p.id);
      ui.info(`项目「${p.name}」已归档`);
      onRefresh();
      await loadProjects();
    } catch (e) {
      ui.error(String(e));
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.9rem" }}>
      {/* 新建项目 */}
      <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
        <strong>{dict.createProject}</strong>
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1.6fr auto", gap: "0.5rem" }}>
          <input className="zf-input" placeholder="slug (如 core-backend)" value={slug} onChange={(e) => setSlug(e.target.value)} />
          <input className="zf-input" placeholder="项目名称" value={name} onChange={(e) => setName(e.target.value)} />
          <input className="zf-input" placeholder="项目简介 (可选)" value={desc} onChange={(e) => setDesc(e.target.value)} />
          <button className="zf-btn zf-btn-primary" onClick={() => void handleCreate()}>
            <IconPlus size={14} /> 创建项目
          </button>
        </div>
      </div>

      {/* 视图与搜索过滤条 */}
      <div className="zf-card" style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
        <button className={`zf-btn ${filterMode === "mine" ? "zf-btn-primary" : ""}`} onClick={() => setFilterMode("mine")}>
          我的活跃项目
        </button>
        <button className={`zf-btn ${filterMode === "discover" ? "zf-btn-primary" : ""}`} onClick={() => setFilterMode("discover")}>
          发现可加入项目
        </button>
        <button className={`zf-btn ${filterMode === "archived" ? "zf-btn-primary" : ""}`} onClick={() => setFilterMode("archived")}>
          包含已归档（可恢复）
        </button>
        <div style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 6, width: 240 }}>
          <IconSearch size={14} />
          <input className="zf-input" placeholder="过滤项目名称或 Slug..." value={searchQ} onChange={(e) => setSearchQ(e.target.value)} />
        </div>
      </div>

      {/* 项目卡片网格 */}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(290px, 1fr))", gap: "0.8rem" }}>
        {filtered.map((p) => {
          const isCurrent = p.id === activeProjectId;
          const isArchived = Boolean(p.archived_at);
          return (
            <div
              key={p.id}
              className="zf-card"
              style={{
                display: "grid",
                gap: "0.55rem",
                borderColor: isCurrent ? "var(--accent-amber)" : undefined,
                opacity: isArchived ? 0.78 : 1,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                <strong style={{ fontSize: "0.95rem" }}>{p.name}</strong>
                <div style={{ display: "flex", gap: 4 }}>
                  {isCurrent && <span className="zf-badge" style={{ color: "var(--accent-amber)" }}>当前</span>}
                  {isArchived && <span className="zf-badge" style={{ color: "var(--status-danger)" }}>已归档</span>}
                </div>
              </div>
              <div style={{ fontSize: "0.75rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
                slug: {p.slug}
              </div>
              <div style={{ fontSize: "0.8rem", color: "var(--text-muted)", minHeight: 20 }}>
                {p.description || "暂无项目描述"}
              </div>
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 4 }}>
                {!isArchived && (
                  <button
                    className={`zf-btn ${isCurrent ? "zf-btn-primary" : ""}`}
                    style={{ fontSize: "0.76rem" }}
                    onClick={() => onSelectProject(p.id)}
                  >
                    <IconCheck size={13} /> {isCurrent ? "当前作用域" : "设为当前项目"}
                  </button>
                )}
                {filterMode === "discover" && !isArchived && (
                  <button
                    className="zf-btn"
                    style={{ fontSize: "0.76rem" }}
                    onClick={() =>
                      void flowExtApi
                        .createJoinRequest(p.id, joinRole, joinReason || "申请加入协同开发")
                        .then(() => {
                          ui.success(`已向「${p.name}」提交入组申请`);
                          return loadActiveDetails();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    申请加入
                  </button>
                )}
                {isArchived ? (
                  <button
                    className="zf-btn zf-btn-primary"
                    style={{ fontSize: "0.76rem" }}
                    onClick={() =>
                      void flowExtApi
                        .restoreProject(p.id)
                        .then(() => {
                          ui.success(`已恢复项目「${p.name}」`);
                          onRefresh();
                          return loadProjects();
                        })
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    恢复项目
                  </button>
                ) : (
                  <button className="zf-btn zf-btn-danger" style={{ fontSize: "0.76rem" }} onClick={() => void handleArchive(p)}>
                    归档
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>

      {/* 申请入组预设角色与原因 */}
      {filterMode === "discover" && (
        <div className="zf-card" style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          <span style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>入组申请参数预设：</span>
          <select className="zf-select" style={{ width: 130 }} value={joinRole} onChange={(e) => setJoinRole(e.target.value)}>
            <option value="operator">operator</option>
            <option value="maintainer">maintainer</option>
            <option value="viewer">viewer</option>
          </select>
          <input className="zf-input" style={{ flex: 1, minWidth: 220 }} placeholder="申请说明 / 原因..." value={joinReason} onChange={(e) => setJoinReason(e.target.value)} />
        </div>
      )}

      {/* 当前选中项目成员、入组审批与关联仓库 */}
      {activeProjectId && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.85rem" }}>
          <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <strong>项目成员 RBAC ({members.length})</strong>
            <div style={{ display: "flex", gap: 6 }}>
              <input className="zf-input" placeholder="成员邮箱..." value={memberEmail} onChange={(e) => setMemberEmail(e.target.value)} />
              <select className="zf-select" style={{ width: 130 }} value={memberRole} onChange={(e) => setMemberRole(e.target.value)}>
                <option value="owner">owner</option>
                <option value="maintainer">maintainer</option>
                <option value="operator">operator</option>
                <option value="viewer">viewer</option>
              </select>
              <button
                className="zf-btn zf-btn-primary"
                onClick={() =>
                  memberEmail.trim() &&
                  void flowApi
                    .upsertMember(activeProjectId, memberEmail.trim(), memberRole)
                    .then(() => {
                      setMemberEmail("");
                      ui.success("成员权限已更新");
                      return loadActiveDetails();
                    })
                    .catch((e) => ui.error(String(e)))
                }
              >
                添加/更新
              </button>
            </div>
            {members.map((m) => (
              <div key={m.user_id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.82rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <span>{m.display_name} ({m.email})</span>
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <span className="zf-badge">{m.role}</span>
                  <button
                    className="zf-btn zf-btn-danger"
                    style={{ padding: "0.18rem 0.45rem" }}
                    onClick={() =>
                      void flowApi
                        .removeMember(activeProjectId, m.user_id)
                        .then(() => loadActiveDetails())
                        .catch((e) => ui.error(String(e)))
                    }
                  >
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
          </div>

          <div className="zf-card" style={{ display: "grid", gap: "0.55rem", alignContent: "start" }}>
            <strong>入组审批 ({joinReqs.length}) & 仓库 ({repos.length})</strong>
            {joinReqs.map((jr) => (
              <div key={jr.id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "0.8rem", borderBottom: "1px solid var(--border-subtle)", padding: "0.3rem 0" }}>
                <div>
                  <code>{jr.requester_user_id.slice(0, 8)}</code> · {jr.requested_role} ·{" "}
                  <span className="zf-badge">{jr.status}</span>
                </div>
                {jr.status === "pending" && (
                  <div style={{ display: "flex", gap: 4 }}>
                    <button className="zf-btn zf-btn-primary" style={{ padding: "0.15rem 0.45rem", fontSize: "0.74rem" }} onClick={() => void flowExtApi.decideJoinRequest(jr.id, true).then(loadActiveDetails).catch((e) => ui.error(String(e)))}>通过</button>
                    <button className="zf-btn zf-btn-danger" style={{ padding: "0.15rem 0.45rem", fontSize: "0.74rem" }} onClick={() => void flowExtApi.decideJoinRequest(jr.id, false).then(loadActiveDetails).catch((e) => ui.error(String(e)))}>拒绝</button>
                  </div>
                )}
              </div>
            ))}
            <div style={{ marginTop: 6, display: "grid", gap: 4 }}>
              {repos.map((rp) => (
                <div key={rp.id} style={{ display: "flex", justifyContent: "space-between", fontSize: "0.8rem", padding: "0.3rem 0", borderBottom: "1px solid var(--border-subtle)" }}>
                  <span><strong>{rp.name}</strong> ({rp.default_branch})</span>
                  <span style={{ color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>{rp.repo_url}</span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
