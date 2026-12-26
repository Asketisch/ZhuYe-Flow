import { useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { ClaimFunnelBucket } from "../../types/flowRoadmap";

interface Props {
  projectId: string | null;
}

/** 认领决策漏斗卡片：展示 24h 内 `claim_outcome × reason` 分布，区分真无任务与围栏/能力位阻塞。 */
export function ClaimFunnelCard({ projectId }: Props) {
  const [items, setItems] = useState<ClaimFunnelBucket[]>([]);

  useEffect(() => {
    void flowRoadmapApi
      .getClaimFunnel(projectId)
      .then((res) => setItems(res.items || []))
      .catch(() => setItems([]));
  }, [projectId]);

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.55rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <strong style={{ fontSize: "0.9rem" }}>任务认领决策漏斗 (24h)</strong>
        <span className="zf-badge">{items.length} 类原因</span>
      </div>
      {items.length === 0 ? (
        <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>暂无认领采样记录。</div>
      ) : (
        <div style={{ display: "grid", gap: 4 }}>
          {items.map((b, idx) => (
            <div
              key={`${b.claim_outcome}-${b.reason}-${idx}`}
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                padding: "0.38rem 0.55rem",
                borderRadius: 6,
                background: "var(--surface-row, var(--bg-subtle))",
                fontSize: "0.78rem",
              }}
            >
              <span>
                <span className="zf-badge" style={{ marginRight: 6 }}>{b.claim_outcome}</span>
                <code>{b.reason}</code>
              </span>
              <strong>{b.count}</strong>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
