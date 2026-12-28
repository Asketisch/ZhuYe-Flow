import { useCallback, useEffect, useState } from "react";
import { flowRoadmapApi } from "../../api/clientRoadmap";
import type { WorkflowPinItem } from "../../types/flowRoadmap";

interface Props {
  workflowId: string | null | undefined;
  selectedNodeId?: string | null;
  onRunStarted?: (runId: string) => void;
}

/** Studio Pin Data 与单节点隔离试跑面板（复用 flowRoadmapApi）。 */
export function StudioPinDebugPanel({ workflowId, selectedNodeId, onRunStarted }: Props) {
  const [pins, setPins] = useState<WorkflowPinItem[]>([]);
  const [nodeId, setNodeId] = useState(selectedNodeId ?? "");
  const [payloadText, setPayloadText] = useState('{\n  "ok": true\n}');
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (selectedNodeId) setNodeId(selectedNodeId);
  }, [selectedNodeId]);

  const loadPins = useCallback(async () => {
    if (!workflowId) {
      setPins([]);
      return;
    }
    try {
      const res = await flowRoadmapApi.listPins(workflowId);
      setPins(res.items || []);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, [workflowId]);

  useEffect(() => {
    void loadPins();
  }, [loadPins]);

  if (!workflowId) return null;

  const handleSavePin = async () => {
    if (!nodeId.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      const parsed = JSON.parse(payloadText);
      await flowRoadmapApi.upsertPin(workflowId, nodeId.trim(), parsed);
      setStatus(`已保存节点 ${nodeId.trim()} 的 Pin 输出`);
      await loadPins();
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDeletePin = async (nid: string) => {
    setBusy(true);
    try {
      await flowRoadmapApi.deletePin(workflowId, nid);
      await loadPins();
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleTestRun = async () => {
    if (!nodeId.trim()) return;
    setBusy(true);
    setStatus(null);
    try {
      const res = await flowRoadmapApi.testRunNode(workflowId, nodeId.trim(), {});
      setStatus(`已发起单节点试跑：${res.run.id.slice(0, 8)}`);
      onRunStarted?.(res.run.id);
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
        Pin Data &amp; 单节点试跑 ({pins.length})
      </div>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <input
          className="zf-input"
          value={nodeId}
          onChange={(e) => setNodeId(e.target.value)}
          placeholder="节点 ID"
          style={{ flex: 1, minWidth: 120, fontSize: "0.74rem" }}
        />
        <button type="button" className="zf-btn" disabled={busy || !nodeId.trim()} onClick={() => void handleSavePin()}>
          保存 Pin
        </button>
        <button type="button" className="zf-btn" disabled={busy || !nodeId.trim()} onClick={() => void handleTestRun()}>
          单节点试跑
        </button>
      </div>
      <textarea
        className="zf-input"
        rows={3}
        value={payloadText}
        onChange={(e) => setPayloadText(e.target.value)}
        placeholder="Pin 输出 JSON"
        style={{ fontSize: "0.72rem", fontFamily: "var(--font-mono, monospace)" }}
      />
      {status && <div style={{ fontSize: "0.72rem", color: "var(--text-secondary)" }}>{status}</div>}
      {pins.length > 0 && (
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {pins.map((p) => (
            <span key={p.node_id} className="zf-badge" style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>
              {p.node_id}
              <button
                type="button"
                onClick={() => void handleDeletePin(p.node_id)}
                style={{ background: "none", border: "none", cursor: "pointer", padding: 0, color: "inherit" }}
                aria-label={`删除 ${p.node_id} Pin`}
              >
                ×
              </button>
            </span>
          ))}
        </div>
      )}
    </div>
  );
}
