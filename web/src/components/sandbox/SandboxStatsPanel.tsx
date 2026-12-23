import { useEffect, useState } from "react";
import { fetchSseStream } from "../../api/client";
import { flowExtApi } from "../../api/clientExt";
import type { SandboxProcessEntry, SandboxStatsSample } from "../../types/flowExt";

interface Props {
  sandboxId: string;
}

function fmtBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return `${val.toFixed(val >= 10 ? 1 : 2)} ${units[idx]}`;
}

function Sparkline({ values, color, max }: { values: number[]; color: string; max?: number }) {
  const w = 220;
  const h = 44;
  if (values.length === 0) {
    return (
      <svg width={w} height={h} style={{ background: "var(--bg-canvas)", borderRadius: 6 }}>
        <line x1={0} y1={h - 2} x2={w} y2={h - 2} stroke="var(--border-subtle)" strokeWidth={1} />
      </svg>
    );
  }
  const hi = Math.max(max ?? 1, ...values, 1);
  const step = values.length > 1 ? w / (values.length - 1) : w;
  const pts = values
    .map((v, i) => `${(i * step).toFixed(1)},${(h - 4 - (Math.min(v, hi) / hi) * (h - 8)).toFixed(1)}`)
    .join(" ");
  return (
    <svg width={w} height={h} viewBox={`0 0 ${w} ${h}`} style={{ width: "100%", height: h, background: "var(--bg-canvas)", borderRadius: 6 }}>
      <polyline fill="none" stroke={color} strokeWidth={2} points={pts} />
    </svg>
  );
}

export function SandboxStatsPanel({ sandboxId }: Props) {
  const [samples, setSamples] = useState<SandboxStatsSample[]>([]);
  const [procs, setProcs] = useState<SandboxProcessEntry[]>([]);
  const [procErr, setProcErr] = useState<string | null>(null);

  useEffect(() => {
    setSamples([]);
    const ctrl = new AbortController();
    void fetchSseStream(flowExtApi.sandboxConsoleSsePath(sandboxId, "stats"), {
      signal: ctrl.signal,
      onEvent: (name, data) => {
        if (name !== "frames" || !Array.isArray(data)) return;
        for (const frame of data as Array<{ data?: string }>) {
          if (!frame.data) continue;
          try {
            const parsed = JSON.parse(frame.data) as SandboxStatsSample;
            if (typeof parsed.cpu_percent === "number") {
              setSamples((prev) => [...prev.slice(-29), parsed]);
            }
          } catch {
            // 忽略非 JSON 心跳帧
          }
        }
      },
    });
    return () => ctrl.abort();
  }, [sandboxId]);

  async function refreshTop() {
    setProcErr(null);
    try {
      const res = await flowExtApi.getSandboxTop(sandboxId);
      setProcs(res.items ?? []);
    } catch (e) {
      setProcErr(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    void refreshTop();
  }, [sandboxId]);

  const latest = samples[samples.length - 1] ?? null;
  const memPct =
    latest && latest.memory_limit_bytes > 0
      ? ((latest.memory_used_bytes / latest.memory_limit_bytes) * 100).toFixed(1)
      : "0";

  return (
    <div style={{ display: "grid", gap: "0.85rem" }}>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: "0.7rem" }}>
        <div className="zf-card" style={{ padding: "0.65rem", display: "grid", gap: 6 }}>
          <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem" }}>
            <span style={{ color: "var(--text-muted)" }}>CPU</span>
            <strong style={{ fontFamily: "var(--font-mono)" }}>{latest ? `${latest.cpu_percent.toFixed(1)}%` : "-"}</strong>
          </div>
          <Sparkline values={samples.map((s) => s.cpu_percent)} color="var(--status-running)" max={100} />
        </div>
        <div className="zf-card" style={{ padding: "0.65rem", display: "grid", gap: 6 }}>
          <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem" }}>
            <span style={{ color: "var(--text-muted)" }}>内存</span>
            <strong style={{ fontFamily: "var(--font-mono)" }}>
              {latest ? `${fmtBytes(latest.memory_used_bytes)} (${memPct}%)` : "-"}
            </strong>
          </div>
          <Sparkline
            values={samples.map((s) => s.memory_used_bytes)}
            color="var(--accent-amber)"
            max={latest?.memory_limit_bytes || undefined}
          />
        </div>
        <div className="zf-card" style={{ padding: "0.65rem", display: "grid", gap: 6 }}>
          <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem" }}>
            <span style={{ color: "var(--text-muted)" }}>PIDs / 网络 / 块 IO</span>
            <strong style={{ fontFamily: "var(--font-mono)" }}>{latest ? `${latest.pids}` : "-"}</strong>
          </div>
          <div style={{ fontSize: "0.73rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
            Net: {latest ? `↓${fmtBytes(latest.net_rx_bytes)} ↑${fmtBytes(latest.net_tx_bytes)}` : "-"}
          </div>
          <div style={{ fontSize: "0.73rem", color: "var(--text-muted)", fontFamily: "var(--font-mono)" }}>
            IO: {latest ? `R ${fmtBytes(latest.block_read_bytes)} W ${fmtBytes(latest.block_write_bytes)}` : "-"}
          </div>
        </div>
      </div>

      <div style={{ display: "grid", gap: "0.45rem" }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong style={{ fontSize: "0.84rem" }}>容器内进程列表（docker top）</strong>
          <button className="zf-btn" style={{ padding: "0.2rem 0.55rem", fontSize: "0.74rem" }} onClick={() => void refreshTop()}>
            刷新进程
          </button>
        </div>
        {procErr ? (
          <div style={{ fontSize: "0.78rem", color: "var(--status-danger)" }}>{procErr}</div>
        ) : procs.length === 0 ? (
          <div style={{ fontSize: "0.78rem", color: "var(--text-muted)" }}>暂无运行中进程数据（确认容器处于 running 状态）。</div>
        ) : (
          <div style={{ overflowX: "auto" }}>
            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "0.75rem", fontFamily: "var(--font-mono)" }}>
              <thead>
                <tr style={{ textAlign: "left", color: "var(--text-muted)", borderBottom: "1px solid var(--border-subtle)" }}>
                  <th style={{ padding: "4px 6px" }}>PID</th>
                  <th style={{ padding: "4px 6px" }}>USER</th>
                  <th style={{ padding: "4px 6px" }}>CPU%</th>
                  <th style={{ padding: "4px 6px" }}>MEM%</th>
                  <th style={{ padding: "4px 6px" }}>CMD</th>
                </tr>
              </thead>
              <tbody>
                {procs.map((p, idx) => (
                  <tr key={`${p.pid}-${idx}`} style={{ borderBottom: "1px solid var(--border-subtle)" }}>
                    <td style={{ padding: "4px 6px" }}>{p.pid}</td>
                    <td style={{ padding: "4px 6px" }}>{p.user}</td>
                    <td style={{ padding: "4px 6px" }}>{p.cpu}</td>
                    <td style={{ padding: "4px 6px" }}>{p.mem}</td>
                    <td style={{ padding: "4px 6px", wordBreak: "break-all" }}>{p.command}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  );
}
