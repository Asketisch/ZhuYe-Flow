import { useCallback, useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { RunCheckpointItem } from "../../types/flowRoadmap";

interface Props {
  runId: string;
  onForked?: (newRunId: string) => void;
}

/** Run 检查点时间线、非破坏式分叉与 A/B 对比面板。 */
export function RunCheckpointForkPanel({ runId, onForked }: Props) {
  const [checkpoints, setCheckpoints] = useState<RunCheckpointItem[]>([]);
  const [forks, setForks] = useState<Array<[string, string, string | null, string]>>([]);
  const [forkNodeId, setForkNodeId] = useState("");
  const [compareTarget, setCompareTarget] = useState("");
  const [compareText, setCompareText] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await flowRoadmapApi.listCheckpoints(runId);
      setCheckpoints(res.checkpoints || []);
      setForks(res.forks || []);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, [runId]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleFork = async () => {
    if (!forkNodeId.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      const res = await flowRoadmapApi.forkRun(runId, forkNodeId.trim());
      setStatus(`已创建分叉 Run：${res.run.id.slice(0, 8)}`);
      setCompareTarget(res.run.id);
      await load();
      onForked?.(res.run.id);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleCompare = async () => {
    if (!compareTarget.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      const res = await flowRoadmapApi.compareRuns(runId, compareTarget.trim());
      setCompareText(
        `A(${res.run_a.status}, score=${res.run_a.eval_score ?? "-"}) vs B(${res.run_b.status}, score=${res.run_b.eval_score ?? "-"})`,
      );
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      style={{
        borderTop: "1px solid var(--border-alpha-md, var(--border-subtle))",
        padding: "0.6rem 0.75rem",
        display: "grid",
        gap: 6,
      }}
    >
      <div style={{ fontSize: "0.75rem", fontWeight: 600, color: "var(--text-secondary)" }}>
        检查点 ({checkpoints.length}) · 分叉 ({forks.length})
      </div>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <input
          className="zf-input"
          value={forkNodeId}
          onChange={(e) => setForkNodeId(e.target.value)}
          placeholder="分叉起点 node_id"
          style={{ flex: 1, minWidth: 130, fontSize: "0.74rem" }}
        />
        <button type="button" className="zf-btn" disabled={busy || !forkNodeId.trim()} onClick={() => void handleFork()}>
          分叉运行
        </button>
        <input
          className="zf-input"
          value={compareTarget}
          onChange={(e) => setCompareTarget(e.target.value)}
          placeholder="对比 Run ID"
          style={{ flex: 1, minWidth: 160, fontSize: "0.74rem" }}
        />
        <button type="button" className="zf-btn" disabled={busy || !compareTarget.trim()} onClick={() => void handleCompare()}>
          A/B 对比
        </button>
      </div>
      {compareText && <div style={{ fontSize: "0.72rem", color: "var(--text-primary)" }}>{compareText}</div>}
      {status && <div style={{ fontSize: "0.72rem", color: "var(--text-secondary)" }}>{status}</div>}
    </div>
  );
}
