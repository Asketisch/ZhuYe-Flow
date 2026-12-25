import { useEffect, useRef, useState } from "react";
import { flowExtApi } from "../../api/clientExt";

interface Props {
  sandboxId: string;
}

interface TermLine {
  id: number;
  stream: string;
  text: string;
}

const ANSI_STRIP = /\x1b\[[0-9;]*[a-zA-Z]/g;

export function SandboxTerminal({ sandboxId }: Props) {
  const [shell, setShell] = useState("/bin/sh");
  const [connected, setConnected] = useState(false);
  const [lines, setLines] = useState<TermLine[]>([]);
  const [input, setInput] = useState("");
  const [history, setHistory] = useState<string[]>([]);
  const [histIdx, setHistIdx] = useState<number>(-1);
  const wsRef = useRef<WebSocket | null>(null);
  const seqRef = useRef(0);
  const bottomRef = useRef<HTMLDivElement | null>(null);

  function connect() {
    wsRef.current?.close();
    setConnected(false);
    const ws = new WebSocket(flowExtApi.sandboxTerminalWsUrl(sandboxId, shell));
    wsRef.current = ws;
    ws.onopen = () => {
      if (wsRef.current !== ws) return;
      setConnected(true);
      seqRef.current += 1;
      setLines((prev) => [...prev, { id: seqRef.current, stream: "sys", text: `[connected via ${shell}]` }]);
    };
    ws.onmessage = (ev) => {
      if (wsRef.current !== ws) return;
      try {
        const msg = JSON.parse(String(ev.data)) as { event?: string; stream?: string; data?: string };
        if (msg.event === "closed") {
          setConnected(false);
          seqRef.current += 1;
          setLines((prev) => [...prev, { id: seqRef.current, stream: "sys", text: "[session closed]" }]);
          return;
        }
        if (typeof msg.data === "string") {
          seqRef.current += 1;
          setLines((prev) => [
            ...prev.slice(-499),
            { id: seqRef.current, stream: msg.stream ?? "stdout", text: msg.data!.replace(ANSI_STRIP, "") },
          ]);
        }
      } catch {
        seqRef.current += 1;
        setLines((prev) => [...prev.slice(-499), { id: seqRef.current, stream: "stdout", text: String(ev.data) }]);
      }
    };
    ws.onclose = () => {
      if (wsRef.current !== ws) return;
      setConnected(false);
    };
    ws.onerror = () => {
      if (wsRef.current !== ws) return;
      setConnected(false);
    };
  }

  useEffect(() => {
    connect();
    return () => wsRef.current?.close();
  }, [sandboxId, shell]);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [lines.length]);

  function sendCommand() {
    const ws = wsRef.current;
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    const cmd = input;
    ws.send(`${cmd}\n`);
    seqRef.current += 1;
    setLines((prev) => [...prev.slice(-499), { id: seqRef.current, stream: "stdin", text: `$ ${cmd}` }]);
    if (cmd.trim()) {
      setHistory((prev) => [cmd, ...prev.slice(0, 49)]);
    }
    setHistIdx(-1);
    setInput("");
  }

  function sendCtrlC() {
    if (wsRef.current?.readyState === WebSocket.OPEN) {
      wsRef.current.send("\u0003");
    }
  }

  return (
    <div style={{ display: "grid", gap: "0.5rem" }}>
      <div style={{ display: "flex", gap: "0.45rem", alignItems: "center", flexWrap: "wrap" }}>
        <select className="zf-select" style={{ width: 140 }} value={shell} onChange={(e) => setShell(e.target.value)}>
          <option value="/bin/sh">/bin/sh</option>
          <option value="/bin/bash">/bin/bash</option>
        </select>
        <span className="zf-badge" style={{ color: connected ? "var(--status-success)" : "var(--status-danger)" }}>
          {connected ? "WS 已连接" : "已断开"}
        </span>
        <button className="zf-btn" onClick={connect}>重连</button>
        <button className="zf-btn" onClick={sendCtrlC} disabled={!connected}>Ctrl+C</button>
        <button className="zf-btn" onClick={() => setLines([])}>清屏</button>
      </div>

      <div
        style={{
          background: "var(--bg-terminal)",
          color: "var(--text-terminal)",
          border: "1px solid var(--border-subtle)",
          borderRadius: "var(--radius-sm)",
          padding: "0.6rem 0.7rem",
          fontFamily: "var(--font-mono)",
          fontSize: "0.76rem",
          height: 300,
          overflowY: "auto",
          whiteSpace: "pre-wrap",
          wordBreak: "break-all",
        }}
      >
        {lines.map((l) => (
          <div
            key={l.id}
            style={{
              color:
                l.stream === "stderr"
                  ? "var(--status-danger)"
                  : l.stream === "stdin"
                  ? "var(--text-terminal)"
                  : l.stream === "sys"
                  ? "var(--text-muted)"
                  : "var(--text-terminal)",
              fontWeight: l.stream === "stdin" ? 600 : 400,
            }}
          >
            {l.text}
          </div>
        ))}
        <div ref={bottomRef} />
      </div>

      <div style={{ display: "flex", gap: "0.45rem" }}>
        <input
          className="zf-input"
          style={{ fontFamily: "var(--font-mono)" }}
          placeholder="输入命令后按 Enter（↑↓ 翻查历史）"
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              sendCommand();
            } else if (e.key === "ArrowUp" && history.length > 0) {
              e.preventDefault();
              const next = Math.min(history.length - 1, histIdx + 1);
              setHistIdx(next);
              setInput(history[next] ?? "");
            } else if (e.key === "ArrowDown") {
              e.preventDefault();
              const next = histIdx - 1;
              if (next < 0) {
                setHistIdx(-1);
                setInput("");
              } else {
                setHistIdx(next);
                setInput(history[next] ?? "");
              }
            }
          }}
        />
        <button className="zf-btn zf-btn-primary" disabled={!connected} onClick={sendCommand}>
          发送
        </button>
      </div>
    </div>
  );
}
