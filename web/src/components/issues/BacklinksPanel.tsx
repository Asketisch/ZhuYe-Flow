import { useCallback, useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { EntityBacklinkItem } from "../../types/flowRoadmap";

interface Props {
  projectId: string | null | undefined;
  dstType: "issue" | "workflow" | "run" | "sandbox" | "agent_role";
  dstId: string;
  refreshKey?: number;
}

/** 共享双向反向引用面板：展示在评论/讨论/描述中提及当前对象的全部来源条目。 */
export function BacklinksPanel({ projectId, dstType, dstId, refreshKey = 0 }: Props) {
  const [items, setItems] = useState<EntityBacklinkItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!projectId || !dstId) {
      setItems([]);
      setErr(null);
      return;
    }
    setLoading(true);
    setErr(null);
    try {
      const res = await flowRoadmapApi.listBacklinks(projectId, dstType, dstId);
      setItems(res.items || []);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [projectId, dstType, dstId]);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  if (!projectId || (!loading && !err && items.length === 0)) return null;

  return (
    <div
      style={{
        borderTop: "1px solid var(--border-alpha-md, var(--border-subtle))",
        paddingTop: "0.55rem",
        display: "grid",
        gap: 6,
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <div style={{ fontSize: "0.74rem", fontWeight: 600, color: "var(--text-secondary)" }}>
          反向引用 ({items.length})
        </div>
        {err && (
          <button
            type="button"
            className="zf-btn"
            style={{ fontSize: "0.68rem", padding: "0.1rem 0.45rem" }}
            onClick={() => void load()}
          >
            重试
          </button>
        )}
      </div>
      {loading && <div style={{ fontSize: "0.72rem", color: "var(--text-muted)" }}>加载中…</div>}
      {err && <div style={{ fontSize: "0.72rem", color: "var(--status-danger)" }}>反向引用加载失败：{err}</div>}
      {items.length > 0 && (
        <div style={{ display: "grid", gap: 4 }}>
          {items.map((it) => (
            <div
              key={it.id}
              style={{
                padding: "0.35rem 0.55rem",
                borderRadius: "var(--radius-sm)",
                background: "var(--surface-row, var(--bg-subtle))",
                border: "1px solid var(--border-alpha-sm, var(--border-subtle))",
                fontSize: "0.74rem",
                display: "flex",
                gap: 6,
                alignItems: "baseline",
                flexWrap: "wrap",
              }}
            >
              <span className="zf-badge" style={{ fontSize: "0.65rem" }}>
                {it.src_type}:{it.src_id.slice(0, 8)}
              </span>
              <span style={{ color: "var(--text-secondary)" }}>{it.excerpt}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
