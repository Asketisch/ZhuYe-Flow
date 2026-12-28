import type { I18nDict } from "../../i18n/translations";
import type { RunRecord } from "../../types/flow";

interface Props {
  dict: I18nDict;
  runs: RunRecord[];
  onOpenRun: (runId: string) => void;
}

function classifyTile(status: string): { key: "ok" | "live" | "wait" | "fail"; color: string } {
  if (status === "succeeded") return { key: "ok", color: "var(--status-success)" };
  if (status === "failed" || status === "cancelled") return { key: "fail", color: "var(--status-danger)" };
  if (status === "waiting_approval" || status === "waiting_input" || status === "paused") {
    return { key: "wait", color: "var(--status-warning)" };
  }
  return { key: "live", color: "var(--status-running)" };
}

/** 高密度运行与验证状态矩阵：直观呈现近期 Run 的成功/验证中/待人工/失败分布。 */
export function RunStatusMatrixCard({ dict, runs, onOpenRun }: Props) {
  const sample = runs.slice(0, 60);
  if (sample.length === 0) return null;

  const counts = { ok: 0, live: 0, wait: 0, fail: 0 };
  let provenOk = 0;
  for (const r of sample) {
    const c = classifyTile(r.status);
    counts[c.key] += 1;
    // 若运行含工作分支/仓库或快照中配置了验证节点/审批关口，计入证据覆盖统计
    const hasGate = r.workflow_snapshot.workflow.nodes.some(
      (n) =>
        n.kind === "approval" ||
        (n.kind === "agent" && Array.isArray((n as { verification?: unknown[] }).verification) && ((n as { verification?: unknown[] }).verification?.length ?? 0) > 0),
    );
    if (c.key === "ok" && (hasGate || r.work_branch)) {
      provenOk += 1;
    }
  }
  const proofCoverage = counts.ok > 0 ? Math.round((provenOk / counts.ok) * 100) : 0;

  return (
    <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <strong style={{ fontSize: "0.92rem" }}>{dict.matrixTitle}</strong>
          <span className="zf-badge" style={{ fontSize: "0.7rem" }}>
            {dict.matrixProofCoverage}: {proofCoverage}%
          </span>
        </div>
        <div style={{ display: "flex", gap: "0.65rem", fontSize: "0.71rem", color: "var(--text-muted)", flexWrap: "wrap" }}>
          <span>● {dict.matrixSucceeded} {counts.ok}</span>
          <span style={{ color: "var(--status-running)" }}>● {dict.matrixVerifying} {counts.live}</span>
          <span style={{ color: "var(--status-warning)" }}>● {dict.matrixWaiting} {counts.wait}</span>
          <span style={{ color: "var(--status-danger)" }}>● {dict.matrixFailed} {counts.fail}</span>
        </div>
      </div>

      <div
        role="list"
        aria-label={dict.matrixTitle}
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fill, minmax(18px, 1fr))",
          gap: 5,
        }}
      >
        {sample.map((r) => {
          const tile = classifyTile(r.status);
          return (
            <button
              key={r.id}
              type="button"
              role="listitem"
              title={`${r.workflow_snapshot.workflow.name} · #${r.id.slice(0, 8)} · ${r.status}`}
              aria-label={`Run ${r.id.slice(0, 8)} ${r.status}`}
              onClick={() => onOpenRun(r.id)}
              style={{
                height: 18,
                borderRadius: 4,
                border: `1px solid ${tile.color}`,
                background: tile.color,
                opacity: tile.key === "ok" ? 0.8 : 0.92,
                cursor: "pointer",
                padding: 0,
              }}
            />
          );
        })}
      </div>
    </div>
  );
}
