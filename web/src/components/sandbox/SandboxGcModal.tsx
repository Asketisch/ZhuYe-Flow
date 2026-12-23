import { useEffect, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { SandboxGcReport } from "../../types/flowExt";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  onClose: () => void;
  onCleaned: () => void;
}

export function SandboxGcModal({ onClose, onCleaned }: Props) {
  const ui = useUiFeedback();
  const [ttlHours, setTtlHours] = useState(24);
  const [report, setReport] = useState<SandboxGcReport | null>(null);
  const [busy, setBusy] = useState(false);

  async function preview() {
    setBusy(true);
    try {
      setReport(await flowExtApi.gcSandboxes(true, ttlHours));
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    void preview();
  }, []);

  async function executeGc() {
    setBusy(true);
    try {
      const res = await flowExtApi.gcSandboxes(false, ttlHours);
      setReport(res);
      ui.success(`已提交 ${res.total_items} 个临时沙箱清理任务`);
      onCleaned();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0,0,0,0.55)",
        display: "grid",
        placeItems: "center",
        zIndex: 80,
        padding: "1rem",
      }}
    >
      <div className="zf-card" style={{ width: "min(560px, 100%)", display: "grid", gap: "0.75rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>沙箱与工作区磁盘回收（Dry-Run GC）</strong>
          <button className="zf-btn" onClick={onClose}>关闭</button>
        </div>
        <div style={{ display: "flex", gap: "0.5rem", alignItems: "center" }}>
          <span style={{ fontSize: "0.8rem" }}>失败暂留 TTL (小时):</span>
          <input
            type="number"
            className="zf-input"
            style={{ width: 90 }}
            min={1}
            value={ttlHours}
            onChange={(e) => setTtlHours(Math.max(1, Number.parseInt(e.target.value, 10) || 24))}
          />
          <button className="zf-btn" disabled={busy} onClick={() => void preview()}>重新扫描</button>
        </div>
        {report && (
          <div style={{ display: "grid", gap: "0.45rem", fontSize: "0.8rem" }}>
            <div>
              {report.dry_run ? "预计回收" : "已触发清理"} <strong>{report.total_items}</strong> 个候选项
            </div>
            <div style={{ maxHeight: 240, overflowY: "auto", display: "grid", gap: 4 }}>
              {report.items.length === 0 ? (
                <div style={{ color: "var(--text-muted)" }}>当前没有可回收的临时沙箱。</div>
              ) : (
                report.items.map((it, idx) => (
                  <div
                    key={`${it.sandbox_id ?? idx}`}
                    style={{
                      padding: "0.35rem 0.5rem",
                      border: "1px solid var(--border-subtle)",
                      borderRadius: 6,
                      display: "flex",
                      justifyContent: "space-between",
                      fontFamily: "var(--font-mono)",
                      fontSize: "0.74rem",
                    }}
                  >
                    <span>{it.target}</span>
                    <span className="zf-badge">{it.status ?? it.action}</span>
                  </div>
                ))
              )}
            </div>
          </div>
        )}
        <div style={{ display: "flex", justifyContent: "flex-end", gap: "0.5rem" }}>
          <button className="zf-btn" onClick={onClose}>取消</button>
          <button
            className="zf-btn zf-btn-danger"
            disabled={busy || !report || report.total_items === 0 || !report.dry_run}
            onClick={() => void executeGc()}
          >
            确认执行回收
          </button>
        </div>
      </div>
    </div>
  );
}
