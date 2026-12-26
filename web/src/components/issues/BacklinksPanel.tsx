import { useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { EntityBacklinkItem } from "../../types/flowRoadmap";

interface Props {
  projectId: string | null | undefined;
  dstType: "issue" | "workflow" | "run" | "sandbox" | "agent_role";
  dstId: string;
}

/** 共享双向反向引用面板：展示在评论/讨论/描述中提及当前对象的全部来源条目。 */
export function BacklinksPanel({ projectId, dstType, dstId }: Props) {
  const [items, setItems] = useState<EntityBacklinkItem[]>([]);

  useEffect(() => {
    if (!projectId || !dstId) {
      setItems([]);
      return;
    }
    void flowRoadmapApi
      .listBacklinks(projectId, dstType, dstId)
      .then((res) => setItems(res.items || []))
      .catch(() => setItems([]));
  }, [projectId, dstType, dstId]);

  if (!projectId || items.length === 0) return null;

  return (
    <div
      style={{
        borderTop: "1px solid var(--border-alpha-md, var(--border-subtle))",
        paddingTop: "0.55rem",
        display: "grid",
        gap: 6,
      }}
    >
      <div style={{ fontSize: "0.74rem", fontWeight: 600, color: "var(--text-secondary)" }}>
        反向引用 ({items.length})
      </div>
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
    </div>
  );
}
